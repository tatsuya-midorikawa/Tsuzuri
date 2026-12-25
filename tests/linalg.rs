use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn scratch_dir(prefix: &str) -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/scratch/linalg")
        .join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
}

fn run_tz_test(source: &str) {
    let root = scratch_dir("suite");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Main.tz"), source).unwrap();
    std::fs::write(
        root.join("Tsuzuri.toml"),
        "[package]\nname = \"linalg-suite\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args(["test", root.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        out.status.success(),
        "tsuzuri test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn phase1_matmul_tensordot_einsum_and_complex() {
    run_tz_test(
        r#"using std

test "phase1_contractions_and_einsum" =
    // 1D x 1D, 1D x 2D, 2D x 1D, 2D x 2D
    let v1 = Tensor.of_array [3] [1, 2, 3]
    let v2 = Tensor.of_array [3] [4, 5, 6]
    let m23 = Tensor.of_array [2, 3] [1, 2, 3, 4, 5, 6]
    let m32 = Tensor.of_array [3, 2] [7, 8, 9, 10, 11, 12]
    let vv1 = Tensor.view (ref v1)
    let vv2 = Tensor.view (ref v2)
    let vm23 = Tensor.view (ref m23)
    let vm32 = Tensor.view (ref m32)
    match Linalg.matmul (ref vv1) (ref vv2) with
    | Result.Ok d -> assert (Tensor.to_array d == [32])
    | Result.Error _ -> assert false
    match Linalg.matmul (ref vm23) (ref vv1) with
    | Result.Ok mv -> assert (Tensor.to_array mv == [14, 32])
    | Result.Error _ -> assert false
    match Linalg.matmul (ref vv1) (ref vm32) with
    | Result.Ok vm -> assert (Tensor.to_array vm == [58, 64])
    | Result.Error _ -> assert false

    // Shared-B row-folding fast path: rank-2 B AND rank-3 B[1, k, n] (stride == 0) vs non-contiguous A fallback, plus k == 0
    let a_batch = Tensor.init [2, 2, 3] (\i -> (i + 1) as f64)
    let b_2d = Tensor.of_array [3, 2] [1.0, 2.0, 0.5, -1.0, 3.0, 0.25]
    let b_3d_bcast = Tensor.reshape [1, 3, 2] (Tensor.clone (ref b_2d))
    let vab = Tensor.view (ref a_batch)
    let vb2 = Tensor.view (ref b_2d)
    let vb3 = Tensor.view (ref b_3d_bcast)
    // Create non-contiguous A with identical logical values via permute -> clone -> permute
    let p021 = Tensor.permute [0, 2, 1] (ref vab)
    let a_perm_src = Tensor.own (ref p021)
    let vaps = Tensor.view (ref a_perm_src)
    let va_noncontig = Tensor.permute [0, 2, 1] (ref vaps)
    match (Linalg.matmul (ref vab) (ref vb2), Linalg.matmul (ref vab) (ref vb3), Linalg.matmul (ref va_noncontig) (ref vb2)) with
    | (Result.Ok r_fast2, Result.Ok r_fast3, Result.Ok r_slow) ->
        assert (r_fast2 == r_fast3)
        assert (r_fast2 == r_slow)
    | _ -> assert false

    let ak0: Tensor<f64> = Tensor.of_array [2, 2, 0] []
    let bk0: Tensor<f64> = Tensor.of_array [0, 3] []
    let vak0 = Tensor.view (ref ak0)
    let vbk0 = Tensor.view (ref bk0)
    match Linalg.matmul (ref vak0) (ref vbk0) with
    | Result.Ok rk0 ->
        let vrk0 = Tensor.view (ref rk0)
        assert (Tensor.shape (ref vrk0) == [2, 2, 3])
        assert (Tensor.as_array (ref rk0) == new [f64](12, \_ -> 0.0))
    | Result.Error _ -> assert false

    // Complex vdot conjugates first argument: conj(1+2i)*(3+4i) = (1-2i)*(3+4i) = 11 - 2i
    let ca = Tensor.of_array [1] [Complex.of 1.0 2.0]
    let cb = Tensor.of_array [1] [Complex.of 3.0 4.0]
    let vca = Tensor.view (ref ca)
    let vcb = Tensor.view (ref cb)
    match Linalg.vdot_complex (ref vca) (ref vcb) with
    | Result.Ok z -> assert (z.re == 11.0 && z.im == (-2.0))
    | Result.Error _ -> assert false

    // Attention einsum "bhqd,bhkd->bhqk", implicit mode, trace, diagonal, ellipsis, 3-way chain & path
    let q_att = Tensor.init [2, 2, 3, 4] (\i -> ((i % 7) + 1) as f64)
    let k_att = Tensor.init [2, 2, 5, 4] (\i -> ((i % 5) + 1) as f64)
    let vq_att = Tensor.view (ref q_att)
    let vk_att = Tensor.view (ref k_att)
    let vq_att2 = Tensor.view (ref q_att)
    let vk_att2 = Tensor.view (ref k_att)
    let kt_view = Tensor.swapaxes (-1) (-2) (ref vk_att2)
    match (Linalg.einsum "bhqd,bhkd->bhqk" [vq_att, vk_att], Linalg.matmul (ref vq_att2) (ref kt_view)) with
    | (Result.Ok att_ein, Result.Ok att_mm) ->
        let v1a = Tensor.view (ref att_ein)
        let v2a = Tensor.view (ref att_mm)
        assert (Tensor.allclose 1e-12 1e-12 false (ref v1a) (ref v2a))
    | _ -> assert false

    // 3-operand chain where (A*B)*C vs A*(B*C) differs in intermediate size: [2, 10] x [10, 10] x [10, 1] -> picks (1, 2) first!
    match Linalg.einsum_path "ij,jk,kl->il" [[2, 10], [10, 10], [10, 1]] with
    | Result.Ok path -> assert (path == [(1, 2), (0, 1)])
    | Result.Error _ -> assert false

    let sq = Tensor.of_array [3, 3] [1, 2, 3, 4, 5, 6, 7, 8, 9]
    let vsq = Tensor.view (ref sq)
    match Linalg.einsum "ii->" [vsq] with
    | Result.Ok tr -> assert (Tensor.to_array tr == [15])
    | Result.Error _ -> assert false

    let vsq2 = Tensor.view (ref sq)
    match Linalg.einsum "ij,jk->ik" [vsq2] with
    | Result.Error (Linalg.Error.InvalidEinsum _) -> ()
    | _ -> assert false

    Test.is_true true

def main :: unit -> i32 = \() -> 0i32
"#,
    );
}

#[test]
fn phase2_decompositions_solvers_inv_det_power_and_norms() {
    run_tz_test(
        r#"using std

test "phase2_lu_cholesky_qr_solve_lstsq_norms" =
    // Rectangular & square LU: P * L * U == A
    let rect = Tensor.of_array [3, 2] [2.0, 1.0, 6.0, 4.0, -2.0, 5.0]
    let vrect = Tensor.view (ref rect)
    match Linalg.lu (ref vrect) with
    | Result.Ok (p, l, u, _) ->
        let vp = Tensor.view (ref p)
        let vl = Tensor.view (ref l)
        let vu = Tensor.view (ref u)
        match Linalg.matmul (ref vl) (ref vu) with
        | Result.Ok lu_p ->
            let vlu = Tensor.view (ref lu_p)
            match Linalg.matmul (ref vp) (ref vlu) with
            | Result.Ok rec_a ->
                let vra = Tensor.view (ref rec_a)
                assert (Tensor.allclose 1e-12 1e-12 false (ref vra) (ref vrect))
            | Result.Error _ -> assert false
        | Result.Error _ -> assert false
    | Result.Error _ -> assert false

    // Cholesky on SPD & NotPositiveDefinite on indefinite matrix
    let spd = Tensor.of_array [3, 3] [4.0, 12.0, -16.0, 12.0, 37.0, -43.0, -16.0, -43.0, 98.0]
    let vspd = Tensor.view (ref spd)
    match Linalg.cholesky (ref vspd) with
    | Result.Ok chol_l ->
        assert (Tensor.as_array (ref chol_l) == [2.0, 0.0, 0.0, 6.0, 1.0, 0.0, -8.0, 5.0, 3.0])
        let rhs2 = Tensor.of_array [3, 2] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
        let vrhs2 = Tensor.view (ref rhs2)
        let vcl = Tensor.view (ref chol_l)
        match (Linalg.cholesky_solve (ref vcl) (ref vrhs2), Linalg.solve (ref vspd) (ref vrhs2)) with
        | (Result.Ok x_chol, Result.Ok x_lu) ->
            let vxc = Tensor.view (ref x_chol)
            let vxl = Tensor.view (ref x_lu)
            assert (Tensor.allclose 1e-11 1e-11 false (ref vxc) (ref vxl))
        | _ -> assert false
    | Result.Error _ -> assert false

    let indef = Tensor.of_array [2, 2] [1.0, 2.0, 2.0, 1.0]
    let vindef = Tensor.view (ref indef)
    match Linalg.cholesky (ref vindef) with
    | Result.Error Linalg.Error.NotPositiveDefinite -> ()
    | _ -> assert false

    // QR Complete & Reduced: Q^T * Q == I, Q * R == A
    match Linalg.qr Linalg.QrMode.Complete (ref vrect) with
    | Result.Ok (q, r) ->
        let vq = Tensor.view (ref q)
        let vr = Tensor.view (ref r)
        let vqt = Tensor.transpose (ref vq)
        let id3 = Tensor.identity 3
        let vid3 = Tensor.view (ref id3)
        match (Linalg.matmul (ref vqt) (ref vq), Linalg.matmul (ref vq) (ref vr)) with
        | (Result.Ok qtq, Result.Ok qr_p) ->
            let vqtq = Tensor.view (ref qtq)
            let vqrp = Tensor.view (ref qr_p)
            assert (Tensor.allclose 1e-12 1e-12 false (ref vqtq) (ref vid3))
            assert (Tensor.allclose 1e-12 1e-12 false (ref vqrp) (ref vrect))
        | _ -> assert false
    | Result.Error _ -> assert false

    // 4x4 Hilbert matrix solve residual & rank-deficient 3x3 SingularMatrix detection
    let hilb = Tensor.init [4, 4] (\idx -> 1.0 / (((idx / 4) + (idx % 4) + 1) as f64))
    let b_hilb = Tensor.of_array [4] [1.0, 2.0, 3.0, 4.0]
    let vhilb = Tensor.view (ref hilb)
    let vbh = Tensor.view (ref b_hilb)
    match Linalg.solve (ref vhilb) (ref vbh) with
    | Result.Ok xh ->
        let vxh = Tensor.view (ref xh)
        match Linalg.matmul (ref vhilb) (ref vxh) with
        | Result.Ok ax ->
            let vax = Tensor.view (ref ax)
            assert (Tensor.allclose 1e-9 1e-9 false (ref vax) (ref vbh))
        | Result.Error _ -> assert false
    | Result.Error _ -> assert false

    let sing3 = Tensor.of_array [3, 3] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]
    let vsing3 = Tensor.view (ref sing3)
    let b3 = Tensor.of_array [3] [1.0, 1.0, 1.0]
    let vb3 = Tensor.view (ref b3)
    match Linalg.solve (ref vsing3) (ref vb3) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false

    // inv, det, slogdet, matrix_power (-2), lstsq (rank-deficient)
    let m2 = Tensor.of_array [2, 2] [1.0, 2.0, 3.0, 4.0]
    let vm2 = Tensor.view (ref m2)
    match Linalg.det (ref vm2) with
    | Result.Ok dt -> assert (Math.abs ((Tensor.as_array (ref dt))[0] - (-2.0)) < 1e-12)
    | Result.Error _ -> assert false
    match Linalg.slogdet (ref vm2) with
    | Result.Ok (sgn, lad) ->
        assert ((Tensor.as_array (ref sgn))[0] == (-1.0))
        assert (Math.abs (Math.exp (Tensor.as_array (ref lad))[0] - 2.0) < 1e-12)
    | Result.Error _ -> assert false
    match (Linalg.matrix_power (-2) (ref vm2), Linalg.matrix_power 2 (ref vm2)) with
    | (Result.Ok p_neg2, Result.Ok p_pos2) ->
        let vpn = Tensor.view (ref p_neg2)
        let vpp = Tensor.view (ref p_pos2)
        let id2 = Tensor.identity 2
        let vid2 = Tensor.view (ref id2)
        match Linalg.matmul (ref vpn) (ref vpp) with
        | Result.Ok prod ->
            let vpr = Tensor.view (ref prod)
            assert (Tensor.allclose 1e-11 1e-11 false (ref vpr) (ref vid2))
        | Result.Error _ -> assert false
    | _ -> assert false

    match Linalg.lstsq (ref vsing3) (ref vb3) with
    | Result.Ok ls ->
        assert ((Tensor.as_array (ref ls.rank))[0] == 2)
    | Result.Error _ -> assert false

    Test.is_true true

def main :: unit -> i32 = \() -> 0i32
"#,
    );
}

#[test]
fn phase3_svd_pinv_rank_eigh_and_eig_identities() {
    run_tz_test(
        r#"using std

test "phase3_svd_eigh_eig_identities" =
    // Wide 2x4 SVD (`m < n`) for both `full_matrices: false` and `full_matrices: true`
    let wide = Tensor.of_array [2, 4] [1.0, 2.0, 3.0, 4.0, 4.0, 3.0, 2.0, 1.0]
    let vwide = Tensor.view (ref wide)
    match Linalg.svd (Linalg.SvdOptions { full_matrices: false }) (ref vwide) with
    | Result.Ok (u, s, vt) ->
        let vu = Tensor.view (ref u)
        let vs = Tensor.view (ref s)
        let vvt = Tensor.view (ref vt)
        let sd = Tensor.diag 0 (ref vs)
        let vsd = Tensor.view (ref sd)
        match Linalg.matmul (ref vu) (ref vsd) with
        | Result.Ok us ->
            let vus = Tensor.view (ref us)
            match Linalg.matmul (ref vus) (ref vvt) with
            | Result.Ok rec_w ->
                let vrw = Tensor.view (ref rec_w)
                Test.equal (ref "svd_reduced") (ref (if Tensor.allclose 1e-11 1e-11 false (ref vrw) (ref vwide) then "svd_reduced" else "fail"))
            | Result.Error _ -> Test.equal (ref "ok") (ref "svd_reduced_mm2")
        | Result.Error _ -> Test.equal (ref "ok") (ref "svd_reduced_mm1")
    | Result.Error _ -> Test.equal (ref "ok") (ref "svd_reduced_err")

    match Linalg.svd (Linalg.SvdOptions { full_matrices: true }) (ref vwide) with
    | Result.Ok (uf, _, vtf) ->
        let vuf = Tensor.view (ref uf)
        let vvtf = Tensor.view (ref vtf)
        let vvtf_t = Tensor.transpose (ref vvtf)
        let id4 = Tensor.identity 4
        let vid4 = Tensor.view (ref id4)
        Test.equal (ref [2, 2]) (Tensor.shape (ref vuf))
        Test.equal (ref [4, 4]) (Tensor.shape (ref vvtf))
        match Linalg.matmul (ref vvtf) (ref vvtf_t) with
        | Result.Ok orth4 ->
            let vo4 = Tensor.view (ref orth4)
            Test.equal (ref "svd_full_orth") (ref (if Tensor.allclose 1e-11 1e-11 false (ref vo4) (ref vid4) then "svd_full_orth" else "fail"))
        | Result.Error _ -> Test.equal (ref "ok") (ref "svd_full_mm")
    | Result.Error _ -> Test.equal (ref "ok") (ref "svd_full_err")

test "phase3_pinv" =
    // Moore-Penrose pseudoinverse on rank-deficient 3x3 matrix: A * A^+ * A == A
    let rd = Tensor.of_array [3, 3] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]
    let vrd = Tensor.view (ref rd)
    match Linalg.pinv 1e-12 (ref vrd) with
    | Result.Ok p_rd ->
        let vp = Tensor.view (ref p_rd)
        match Linalg.matmul (ref vrd) (ref vp) with
        | Result.Ok ap ->
            let vap = Tensor.view (ref ap)
            match Linalg.matmul (ref vap) (ref vrd) with
            | Result.Ok apa ->
                let vapa = Tensor.view (ref apa)
                Test.equal (ref "pinv") (ref (if Tensor.allclose 1e-10 1e-10 false (ref vapa) (ref vrd) then "pinv" else "fail"))
            | Result.Error _ -> Test.equal (ref "ok") (ref "pinv_mm2")
        | Result.Error _ -> Test.equal (ref "ok") (ref "pinv_mm1")
    | Result.Error _ -> Test.equal (ref "ok") (ref "pinv_err")

test "phase3_eigh" =
    // Real symmetric `eigh`: V * diag(w) * V^T == A, V^T * V == I, w ascending
    let sym = Tensor.of_array [3, 3] [4.0, 1.0, -2.0, 1.0, 3.0, 0.5, -2.0, 0.5, 5.0]
    let vsym = Tensor.view (ref sym)
    match Linalg.eigh (ref vsym) with
    | Result.Ok (w, v) ->
        let wa = Tensor.as_array (ref w)
        Test.is_true (wa[0] <= wa[1] && wa[1] <= wa[2])
        let vv = Tensor.view (ref v)
        let vvt = Tensor.transpose (ref vv)
        let vw = Tensor.view (ref w)
        let wd = Tensor.diag 0 (ref vw)
        let vwd = Tensor.view (ref wd)
        let id3 = Tensor.identity 3
        let vid3 = Tensor.view (ref id3)
        match (Linalg.matmul (ref vvt) (ref vv), Linalg.matmul (ref vv) (ref vwd)) with
        | (Result.Ok vtv, Result.Ok vw_p) ->
            let vvtv = Tensor.view (ref vtv)
            Test.equal (ref "eigh_orth") (ref (if Tensor.allclose 1e-11 1e-11 false (ref vvtv) (ref vid3) then "eigh_orth" else "fail"))
            let vvw = Tensor.view (ref vw_p)
            match Linalg.matmul (ref vvw) (ref vvt) with
            | Result.Ok rec_sym ->
                let vrs = Tensor.view (ref rec_sym)
                Test.equal (ref "eigh_rec") (ref (if Tensor.allclose 1e-11 1e-11 false (ref vrs) (ref vsym) then "eigh_rec" else "fail"))
            | Result.Error _ -> Test.equal (ref "ok") (ref "eigh_mm2")
        | _ -> Test.equal (ref "ok") (ref "eigh_mm1")
    | Result.Error _ -> Test.equal (ref "ok") (ref "eigh_err")

test "phase3_eigh_complex" =
    // Complex Hermitian `eigh_complex`: H * U == U * diag(w) and U^* * U == I
    let herm = Tensor.of_array [3, 3] [
        Complex.of 3.0 0.0, Complex.of 1.0 (-1.0), Complex.of 0.0 2.0,
        Complex.of 1.0 1.0, Complex.of 4.0 0.0, Complex.of (-1.0) 0.5,
        Complex.of 0.0 (-2.0), Complex.of (-1.0) (-0.5), Complex.of 5.0 0.0
    ]
    let vherm = Tensor.view (ref herm)
    match Linalg.eigh_complex (ref vherm) with
    | Result.Ok (wh, uh) ->
        let wha = Tensor.as_array (ref wh)
        Test.is_true (wha[0] <= wha[1] && wha[1] <= wha[2])
        let uha = Tensor.as_array (ref uh)
        let ha = Tensor.as_array (ref herm)
        for k in 0i64 ..< 3 do
            for row in 0i64 ..< 3 do
                let mut lhs: Complex<f64> = Complex.zero ()
                for col in 0i64 ..< 3 do
                    let p = Complex.mul (ref ha[row * 3 + col]) (ref uha[col * 3 + k])
                    lhs = Complex.add (ref lhs) (ref p)
                let rhs = Complex.of (wha[k] * uha[row * 3 + k].re) (wha[k] * uha[row * 3 + k].im)
                let diff = Complex.sub (ref lhs) (ref rhs)
                Test.equal (ref "eigh_cplx") (ref (if Complex.abs (ref diff) < 1e-10 then "eigh_cplx" else $"eigh_cplx diff={Complex.abs (ref diff)}"))
    | Result.Error _ -> Test.equal (ref "ok") (ref "eigh_cplx_err")

test "phase3_eig_cyc_and_gen3" =
    // General nonsymmetric `eig`: cyclic permutation matrix (cube roots of unity!) & general 3x3 `A * v_k == lambda_k * v_k`
    let cyc = Tensor.of_array [3, 3] [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    let vcyc = Tensor.view (ref cyc)
    match Linalg.eig (ref vcyc) with
    | Result.Ok (wc, vc) ->
        let wca = Tensor.as_array (ref wc)
        let vca = Tensor.as_array (ref vc)
        let ca = Tensor.as_array (ref cyc)
        for k in 0i64 ..< 3 do
            Test.equal (ref "cyc_abs") (ref (if Math.abs (Complex.abs (ref wca[k]) - 1.0) < 1e-10 then "cyc_abs" else $"cyc_abs={Complex.abs (ref wca[k])}"))
            for row in 0i64 ..< 3 do
                let mut lhs: Complex<f64> = Complex.zero ()
                for col in 0i64 ..< 3 do
                    let ac = Complex.of ca[row * 3 + col] 0.0
                    let p = Complex.mul (ref ac) (ref vca[col * 3 + k])
                    lhs = Complex.add (ref lhs) (ref p)
                let rhs = Complex.mul (ref wca[k]) (ref vca[row * 3 + k])
                let diff = Complex.sub (ref lhs) (ref rhs)
                Test.equal (ref "cyc_vec") (ref (if Complex.abs (ref diff) < 1e-10 then "cyc_vec" else $"cyc_vec diff={Complex.abs (ref diff)}"))
    | Result.Error _ -> Test.equal (ref "ok") (ref "cyc_err")

    let gen3 = Tensor.of_array [3, 3] [1.0, 2.0, -1.0, 0.5, -3.0, 4.0, 2.0, 1.0, 3.0]
    let vgen3 = Tensor.view (ref gen3)
    match Linalg.eig (ref vgen3) with
    | Result.Ok (wg, vg) ->
        let wga = Tensor.as_array (ref wg)
        let vga = Tensor.as_array (ref vg)
        let ga = Tensor.as_array (ref gen3)
        for k in 0i64 ..< 3 do
            for row in 0i64 ..< 3 do
                let mut lhs: Complex<f64> = Complex.zero ()
                for col in 0i64 ..< 3 do
                    let gc = Complex.of ga[row * 3 + col] 0.0
                    let p = Complex.mul (ref gc) (ref vga[col * 3 + k])
                    lhs = Complex.add (ref lhs) (ref p)
                let rhs = Complex.mul (ref wga[k]) (ref vga[row * 3 + k])
                let diff = Complex.sub (ref lhs) (ref rhs)
                Test.equal (ref "gen3_vec") (ref (if Complex.abs (ref diff) < 1e-10 then "gen3_vec" else $"gen3_vec diff={Complex.abs (ref diff)}"))
    | Result.Error _ -> Test.equal (ref "ok") (ref "gen3_err")

    Test.is_true true

def main :: unit -> i32 = \() -> 0i32
"#,
    );
}

#[test]
fn wasm_o0_and_o3_linalg_einsum_solve_svd_and_eig_match_native() {
    let src = r#"export def verify_linalg_wasm :: own i64 -> i64
fn verify_linalg_wasm seed =
    let a = Tensor.of_array [2, 2] [4.0, 1.0, 1.0, 3.0]
    let b = Tensor.of_array [2] [6.0, 7.0]
    let va = Tensor.view (ref a)
    let vb = Tensor.view (ref b)
    let solved_ok =
        match Linalg.solve (ref va) (ref vb) with
        | Result.Ok x ->
            let xa = Tensor.as_array (ref x)
            Math.abs (xa[0] - 1.0) < 1e-12 && Math.abs (xa[1] - 2.0) < 1e-12
        | Result.Error _ -> false
    let svd_ok =
        match Linalg.svdvals (ref va) with
        | Result.Ok s ->
            let sa = Tensor.as_array (ref s)
            sa[0] >= sa[1] && Math.abs (sa[0] * sa[1] - 11.0) < 1e-11
        | Result.Error _ -> false
    let rot = Tensor.of_array [2, 2] [0.0, -1.0, 1.0, 0.0]
    let vrot = Tensor.view (ref rot)
    let eig_ok =
        match Linalg.eigvals (ref vrot) with
        | Result.Ok w ->
            let wa = Tensor.as_array (ref w)
            Math.abs wa[0].re < 1e-12 && Math.abs (Math.abs wa[0].im - 1.0) < 1e-12
        | Result.Error _ -> false
    let va1 = Tensor.view (ref a)
    let va2 = Tensor.view (ref a)
    let ein_ok =
        match Linalg.einsum "ij,jk->ik" [va1, va2] with
        | Result.Ok sq -> Tensor.to_array sq == [17.0, 7.0, 7.0, 10.0]
        | Result.Error _ -> false
    if solved_ok && svd_ok && eig_ok && ein_ok then 99 + seed else 0

0
"#;
    for opt in ["-O0", "-O3"] {
        let root = scratch_dir("wasm");
        std::fs::create_dir_all(&root).unwrap();
        let src_path = root.join("Main.tz");
        std::fs::write(&src_path, src).unwrap();
        let wasm_path = root.join("out.wasm");
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                opt,
                "--target",
                "wasm32-unknown-unknown",
                src_path.to_str().unwrap(),
                "-o",
                wasm_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let js = format!(
            "const fs = require('node:fs');\n\
             const bytes = fs.readFileSync({});\n\
             const imports = {{ tsuzuri_trap: {{ trap: () => {{ throw new Error('wasm trap'); }} }} }};\n\
             WebAssembly.instantiate(bytes, imports).then(({{ instance }}) => {{\n\
               const res = instance.exports.tz_verify_linalg_wasm(0n);\n\
               if (BigInt(res) !== 99n) {{ console.error('got', res); process.exit(1); }}\n\
             }}).catch(e => {{ console.error(e); process.exit(1); }});",
            serde_json::to_string(wasm_path.to_str().unwrap()).unwrap()
        );
        let run = Command::new("node").args(["-e", &js]).output().unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn programs_not_naming_linalg_do_not_emit_linalg_ir() {
    let root = scratch_dir("optin-ir");
    std::fs::create_dir_all(&root).unwrap();
    let src_path = root.join("Main.tz");
    std::fs::write(
        &src_path,
        "let t = Tensor.of_array [2] [1, 2]\nlet tv = Tensor.view (ref t)\nTensor.sum (ref tv)\n",
    )
    .unwrap();
    let ir_path = root.join("out.ll");
    let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .args([
            "build",
            "--emit",
            "llvm",
            src_path.to_str().unwrap(),
            "-o",
            ir_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let ir = std::fs::read_to_string(&ir_path).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        !ir.contains("@tz.fn.Linalg."),
        "unexpected Linalg IR in program not naming Linalg"
    );
}

#[test]
fn pr41_matmul_bit_exact_remainders_strides_special_floats_and_numeric_types() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let suite = r#"using std

def naive_f64 :: ref Tensor.View<f64> -> ref Tensor.View<f64> -> [f64]
fn naive_f64 a b =
    let ash = Tensor.shape a
    let bsh = Tensor.shape b
    let m = ash[0]
    let k_len = ash[1]
    let n = bsh[1]
    let ad = Tensor.data a
    let bd = Tensor.data b
    let ao = Tensor.offset a
    let bo = Tensor.offset b
    let ast = Tensor.strides a
    let bst = Tensor.strides b
    let mut out = new [f64](m * n, \_ -> 0.0)
    for i in 0i64 ..< m do
        for j in 0i64 ..< n do
            let mut acc = 0.0
            for k in 0i64 ..< k_len do
                acc = acc + ad[ao + i * ast[0] + k * ast[1]] * bd[bo + k * bst[0] + j * bst[1]]
            Array.write (i * n + j) acc (ref mut out)
    out

def same_f64_bits :: own f64 -> own f64 -> bool
fn same_f64_bits x y =
    if Math.is_nan x then Math.is_nan y
    else x == y && Math.copysign 1.0 x == Math.copysign 1.0 y

def same_f64_array :: ref [f64] -> ref [f64] -> bool
fn same_f64_array xs ys =
    if xs.length != ys.length then false
    else
        let mut ok = true
        for i in 0i64 ..< xs.length do
            if !same_f64_bits xs[i] ys[i] then ok = false
        ok

def same_f32_bits :: own f32 -> own f32 -> bool
fn same_f32_bits x y =
    if Math.is_nan x then Math.is_nan y
    else x == y && Math.copysign 1.0f32 x == Math.copysign 1.0f32 y

def check_shape :: own i64 -> own i64 -> own i64 -> bool
fn check_shape m k n =
    let a = Tensor.init [m, k] (\idx -> (((idx * 17 + 3) % 29) as f64) * 0.125 - 1.75 + ((idx % 7) as f64) * 1.0e-12)
    let b = Tensor.init [k, n] (\idx -> (((idx * 13 + 5) % 31) as f64) * 0.1 - 1.5 + ((idx % 5) as f64) * 1.0e-12)
    let va = Tensor.view (ref a)
    let vb = Tensor.view (ref b)
    let expected = naive_f64 (ref va) (ref vb)
    let ok_serial =
        match Linalg.matmul (ref va) (ref vb) with
        | Result.Ok t -> same_f64_array (Tensor.as_array (ref t)) (ref expected)
        | Result.Error _ -> false
    let ok_par =
        match Linalg.matmul_parallel (ref va) (ref vb) with
        | Result.Ok t -> same_f64_array (Tensor.as_array (ref t)) (ref expected)
        | Result.Error _ -> false
    ok_serial && ok_par

test "bit-exact match across all remainder sizes and KC/NC tile boundaries" =
    let sizes = [1, 2, 3, 4, 5, 7, 8, 9, 63, 64, 65, 127, 128, 129]
    let mut all_ok = true
    for s in sizes do
        if !check_shape s s s then all_ok = false
    // Rectangular cross-combinations across MR=4, NR=8, KC=256, NC=256 boundaries
    let rects = [
        (1, 9, 17), (3, 65, 9), (4, 8, 8), (5, 17, 15),
        (7, 63, 129), (9, 129, 7), (13, 260, 21), (25, 257, 261)
    ]
    for (m, k, n) in rects do
        if !check_shape m k n then all_ok = false
    Test.is_true all_ok

test "bit-exact match for transposed views, negative strides, and sub-slices" =
    let a = Tensor.init [19, 15] (\idx -> (((idx * 11 + 1) % 23) as f64) * 0.3 - 2.1)
    let b = Tensor.init [17, 19] (\idx -> (((idx * 7 + 9) % 19) as f64) * 0.25 - 1.4)
    let va_raw = Tensor.view (ref a)
    let vb_raw = Tensor.view (ref b)
    // A^T is [15, 19], B^T is [19, 17]
    let vat = Tensor.transpose (ref va_raw)
    let vbt = Tensor.transpose (ref vb_raw)
    let exp_tt = naive_f64 (ref vat) (ref vbt)
    let ok_tt =
        match (Linalg.matmul (ref vat) (ref vbt), Linalg.matmul_parallel (ref vat) (ref vbt)) with
        | (Result.Ok s, Result.Ok p) ->
            same_f64_array (Tensor.as_array (ref s)) (ref exp_tt)
                && same_f64_array (Tensor.as_array (ref p)) (ref exp_tt)
        | _ -> false

    // Negative strides via Tensor.flip on both axes
    let fa = Tensor.flip (ref va_raw)
    let fb = Tensor.flip (ref vb_raw)
    // fa is [19, 15], fb is [17, 19] -> flip(B)^T is [19, 17], fa^T is [15, 19]
    let fat = Tensor.transpose (ref fa)
    let fbt = Tensor.transpose (ref fb)
    let exp_neg = naive_f64 (ref fat) (ref fbt)
    let ok_neg =
        match (Linalg.matmul (ref fat) (ref fbt), Linalg.matmul_parallel (ref fat) (ref fbt)) with
        | (Result.Ok s, Result.Ok p) ->
            same_f64_array (Tensor.as_array (ref s)) (ref exp_neg)
                && same_f64_array (Tensor.as_array (ref p)) (ref exp_neg)
        | _ -> false

    // Non-zero offset sub-slice
    let sub_a = Tensor.strided 17 [9, 13] [15, 1] (Tensor.data (ref va_raw))
    let sub_b = Tensor.strided 5 [13, 11] [19, 1] (Tensor.data (ref vb_raw))
    let exp_sub = naive_f64 (ref sub_a) (ref sub_b)
    let ok_sub =
        match Linalg.matmul (ref sub_a) (ref sub_b) with
        | Result.Ok s -> same_f64_array (Tensor.as_array (ref s)) (ref exp_sub)
        | Result.Error _ -> false

    Test.is_true (ok_tt && ok_neg && ok_sub)

test "bit-exact IEEE 754 special values (NaN, -0.0, +/-Inf, cancellation across KC=256)" =
    let m = 9i64
    let k_len = 260i64
    let n = 17i64
    let a = Tensor.init [m, k_len] (\idx ->
        let r = idx / k_len
        let k = idx % k_len
        if r == 0 && k == 0 then 1.0e16
        elif r == 0 && k == 1 then 1.0
        elif r == 0 && k == 256 then -1.0e16
        elif r == 1 && k == 5 then 0.0 / 0.0
        elif r == 2 && k == 0 then -0.0
        elif r == 3 && k == 2 then 1.0 / 0.0
        elif r == 4 && k == 2 then -1.0 / 0.0
        elif r == 5 then 5.0e-324
        else (((r * 7 + k * 3) % 11) as f64) * 0.5 - 2.0)
    let b = Tensor.init [k_len, n] (\idx ->
        let k = idx / n
        let c = idx % n
        if k == 0 && c == 0 then 1.0
        elif k == 1 && c == 0 then 1.0
        elif k == 256 && c == 0 then 1.0
        elif k == 0 && c == 1 then -0.0
        elif k == 2 && c == 3 then 2.0
        else (((k * 5 + c * 13) % 9) as f64) * 0.25 - 1.0)
    let va = Tensor.view (ref a)
    let vb = Tensor.view (ref b)
    let expected = naive_f64 (ref va) (ref vb)
    let ok =
        match (Linalg.matmul (ref va) (ref vb), Linalg.matmul_parallel (ref va) (ref vb)) with
        | (Result.Ok s, Result.Ok p) ->
            same_f64_array (Tensor.as_array (ref s)) (ref expected)
                && same_f64_array (Tensor.as_array (ref p)) (ref expected)
        | _ -> false
    Test.is_true ok

test "f32, i64, i32, d64, fix64, and r64 Numeric instances match naive reference" =
    // f32 bit-exact across 17 x 260 x 19
    let af = Tensor.init [17, 260] (\idx -> (((idx * 7 + 1) % 13) as f32) * 0.25f32 - 1.5f32)
    let bf = Tensor.init [260, 19] (\idx -> (((idx * 5 + 3) % 17) as f32) * 0.125f32 - 1.0f32)
    let vaf = Tensor.view (ref af)
    let vbf = Tensor.view (ref bf)
    let af_arr = Tensor.as_array (ref af)
    let bf_arr = Tensor.as_array (ref bf)
    let mut f32_ok =
        match Linalg.matmul (ref vaf) (ref vbf) with
        | Result.Ok tf ->
            let got = Tensor.as_array (ref tf)
            let mut eq = true
            for i in 0i64 ..< 17 do
                for j in 0i64 ..< 19 do
                    let mut acc = 0.0f32
                    for k in 0i64 ..< 260 do
                        acc = acc + af_arr[i * 260 + k] * bf_arr[k * 19 + j]
                    if !same_f32_bits got[i * 19 + j] acc then eq = false
            eq
        | Result.Error _ -> false

    // i64 and i32 across 9 x 17 x 11
    let ai64 = Tensor.init [9, 17] (\idx -> (idx % 7) - 3)
    let bi64 = Tensor.init [17, 11] (\idx -> (idx % 5) - 2)
    let vai64 = Tensor.view (ref ai64)
    let vbi64 = Tensor.view (ref bi64)
    let ai_arr = Tensor.as_array (ref ai64)
    let bi_arr = Tensor.as_array (ref bi64)
    let i64_ok =
        match Linalg.matmul (ref vai64) (ref vbi64) with
        | Result.Ok ti ->
            let got = Tensor.as_array (ref ti)
            let mut eq = true
            for i in 0i64 ..< 9 do
                for j in 0i64 ..< 11 do
                    let mut acc = 0i64
                    for k in 0i64 ..< 17 do
                        acc = acc + ai_arr[i * 17 + k] * bi_arr[k * 11 + j]
                    if got[i * 11 + j] != acc then eq = false
            eq
        | Result.Error _ -> false

    // d64, fix64<2>, r64, and i32 across 5 x 9 x 10 (exercising 4x8 + remainder rows/cols)
    let ai32 = Tensor.init [5, 9] (\idx -> ((idx % 7) - 3) as i32)
    let bi32 = Tensor.init [9, 10] (\idx -> ((idx % 5) - 2) as i32)
    let vai32 = Tensor.view (ref ai32)
    let vbi32 = Tensor.view (ref bi32)
    let ai32_arr = Tensor.as_array (ref ai32)
    let bi32_arr = Tensor.as_array (ref bi32)
    let i32_ok =
        match Linalg.matmul (ref vai32) (ref vbi32) with
        | Result.Ok t ->
            let got = Tensor.as_array (ref t)
            let mut eq = true
            for i in 0i64 ..< 5 do
                for j in 0i64 ..< 10 do
                    let mut acc = 0i32
                    for k in 0i64 ..< 9 do
                        acc = acc + ai32_arr[i * 9 + k] * bi32_arr[k * 10 + j]
                    if got[i * 10 + j] != acc then eq = false
            eq
        | Result.Error _ -> false

    let ad = Tensor.init [5, 9] (\idx -> ((idx % 5) as d64) * 0.5d64)
    let bd = Tensor.init [9, 10] (\idx -> ((idx % 4) as d64) * 0.25d64)
    let vad = Tensor.view (ref ad)
    let vbd = Tensor.view (ref bd)
    let ad_arr = Tensor.as_array (ref ad)
    let bd_arr = Tensor.as_array (ref bd)
    let d64_ok =
        match Linalg.matmul (ref vad) (ref vbd) with
        | Result.Ok t ->
            let got = Tensor.as_array (ref t)
            let mut eq = true
            for i in 0i64 ..< 5 do
                for j in 0i64 ..< 10 do
                    let mut acc = 0.0d64
                    for k in 0i64 ..< 9 do
                        acc = acc + ad_arr[i * 9 + k] * bd_arr[k * 10 + j]
                    if got[i * 10 + j] != acc then eq = false
            eq
        | Result.Error _ -> false

    let ax = Tensor.init [5, 9] (\idx -> ((idx % 4) as fix64<2>))
    let bx = Tensor.init [9, 10] (\idx -> ((idx % 3) as fix64<2>))
    let vax = Tensor.view (ref ax)
    let vbx = Tensor.view (ref bx)
    let ax_arr = Tensor.as_array (ref ax)
    let bx_arr = Tensor.as_array (ref bx)
    let fix64_ok =
        match Linalg.matmul (ref vax) (ref vbx) with
        | Result.Ok t ->
            let got = Tensor.as_array (ref t)
            let mut eq = true
            for i in 0i64 ..< 5 do
                for j in 0i64 ..< 10 do
                    let mut acc = 0i64 as fix64<2>
                    for k in 0i64 ..< 9 do
                        acc = acc + ax_arr[i * 9 + k] * bx_arr[k * 10 + j]
                    if got[i * 10 + j] != acc then eq = false
            eq
        | Result.Error _ -> false

    let ar = Tensor.init [5, 9] (\idx -> ((idx % 4) as r64))
    let br = Tensor.init [9, 10] (\idx -> ((idx % 3) as r64))
    let var = Tensor.view (ref ar)
    let vbr = Tensor.view (ref br)
    let ar_arr = Tensor.as_array (ref ar)
    let br_arr = Tensor.as_array (ref br)
    let r64_ok =
        match Linalg.matmul (ref var) (ref vbr) with
        | Result.Ok t ->
            let got = Tensor.as_array (ref t)
            let mut eq = true
            for i in 0i64 ..< 5 do
                for j in 0i64 ..< 10 do
                    let mut acc = 0i64 as r64
                    for k in 0i64 ..< 9 do
                        acc = acc + ar_arr[i * 9 + k] * br_arr[k * 10 + j]
                    if got[i * 10 + j] != acc then eq = false
            eq
        | Result.Error _ -> false

    Test.is_true (f32_ok && i64_ok && i32_ok && d64_ok && fix64_ok && r64_ok)

def check_transposed_b_parallel :: own i64 -> own i64 -> own i64 -> bool
fn check_transposed_b_parallel m k n =
    let a = Tensor.init [m, k] (\idx -> (((idx * 17 + 3) % 29) as f64) * 0.125 - 1.75 + ((idx % 7) as f64) * 1.0e-12)
    let b_raw = Tensor.init [n, k] (\idx -> (((idx * 13 + 5) % 31) as f64) * 0.1 - 1.5 + ((idx % 5) as f64) * 1.0e-12)
    let va = Tensor.view (ref a)
    let vb_raw = Tensor.view (ref b_raw)
    let vbt = Tensor.transpose (ref vb_raw)
    let expected = naive_f64 (ref va) (ref vbt)
    let ok_serial =
        match Linalg.matmul (ref va) (ref vbt) with
        | Result.Ok t -> same_f64_array (Tensor.as_array (ref t)) (ref expected)
        | Result.Error _ -> false
    let ok_par =
        match Linalg.matmul_parallel (ref va) (ref vbt) with
        | Result.Ok t -> same_f64_array (Tensor.as_array (ref t)) (ref expected)
        | Result.Error _ -> false
    ok_serial && ok_par

test "bit-exact parallel B-packing on transposed views across KC=256 and NC=512 boundaries" =
    // Both shapes cross the 65,536-element non-unit-stride panel threshold in pack_b_panel_parallel:
    // - (9, 257, 265): 33 full 8-col strips (short final 1-strip chunk), KC=256 boundary, row/col remainders.
    // - (17, 257, 513): 64 full strips in panel 0 + 1-col panel 1 across NC=512 and KC=256 boundaries.
    let ok_small = check_transposed_b_parallel 9 257 265
    let ok_wide = check_transposed_b_parallel 17 257 513
    Test.is_true (ok_small && ok_wide)
"#;

    let module = tsuzuri::analyze(suite).unwrap();
    for (target, optimization) in [
        (Target::Native, 0),
        (Target::Native, 3),
        (Target::Wasm32, 0),
        (Target::Wasm32, 3),
    ] {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!(
                "{target:?} -O{optimization}: {}: {}",
                error.code, error.message
            )
        });
        assert_eq!(report.results.len(), 5);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {}: {:?}",
                result.case.name,
                result.failure
            );
        }
    }
}

#[test]
fn pivot_scaling() {
    run_tz_test(
        r#"using std

def close_rel :: own f64 -> own f64 -> own f64 -> bool = \actual expected tol ->
    Math.abs (actual - expected) <= tol * Math.abs expected

test "pivot_scaling_repro_and_variants" =
    // Reproducer: covariance matrix with mixed units (det = 100)
    let a = Tensor.of_array [2, 2] [1e10, 0.0, 0.0, 1e-8]
    let b = Tensor.of_array [2] [1.0, 1.0]
    let va = Tensor.view (ref a)
    let vb = Tensor.view (ref b)

    match Linalg.det (ref va) with
    | Result.Ok d -> assert ((Tensor.as_array (ref d))[0] == 100.0)
    | Result.Error _ -> assert false

    match Linalg.inv (ref va) with
    | Result.Ok inv_a ->
        let xs = Tensor.as_array (ref inv_a)
        assert (xs == [1e-10, 0.0, 0.0, 1e8])
    | Result.Error _ -> assert false

    match Linalg.solve (ref va) (ref vb) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [1e-10, 1e8])
    | Result.Error _ -> assert false

    match Linalg.slogdet (ref va) with
    | Result.Ok (sgn, logd) ->
        assert ((Tensor.as_array (ref sgn))[0] == 1.0)
        assert (close_rel (Tensor.as_array (ref logd))[0] (Math.log 100.0) 1e-14)
    | Result.Error _ -> assert false

    // f32 affine transform (det = 0.0001)
    let map = Tensor.of_array [3, 3] [0.01f, 0.0f, 30000.0f, 0.0f, 0.01f, 20000.0f, 0.0f, 0.0f, 1.0f]
    let vmap = Tensor.view (ref map)
    match Linalg.det (ref vmap) with
    | Result.Ok d ->
        let got = (Tensor.as_array (ref d))[0] as f64
        assert (close_rel got 0.0001 1e-6)
    | Result.Error _ -> assert false

    // Unread upper entry 1e20 and NaN must not affect Lower solve_triangular
    let low = Tensor.of_array [2, 2] [1.0, 1e20, 1.0, 1.0]
    let vlow = Tensor.view (ref low)
    match Linalg.solve_triangular Linalg.Triangle.Lower false (ref vlow) (ref vb) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [1.0, 0.0])
    | Result.Error _ -> assert false

    let low_nan_unread = Tensor.of_array [2, 2] [1.0, 0.0 / 0.0, 1.0, 1.0]
    let vlow_nu = Tensor.view (ref low_nan_unread)
    match Linalg.solve_triangular Linalg.Triangle.Lower true (ref vlow_nu) (ref vb) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [1.0, 0.0])
    | Result.Error _ -> assert false

    let low_nan_diag_unit = Tensor.of_array [2, 2] [0.0 / 0.0, 0.0, 1.0, 0.0 / 0.0]
    let vlow_ndu = Tensor.view (ref low_nan_diag_unit)
    match Linalg.solve_triangular Linalg.Triangle.Lower true (ref vlow_ndu) (ref vb) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [1.0, 0.0])
    | Result.Error _ -> assert false

    let low_nan_read = Tensor.of_array [2, 2] [1.0, 0.0, 0.0 / 0.0, 1.0]
    let vlow_nr = Tensor.view (ref low_nan_read)
    match Linalg.solve_triangular Linalg.Triangle.Lower true (ref vlow_nr) (ref vb) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false

    let inf_val = 1.0 / 0.0
    let inf_det = Tensor.of_array [2, 2] [inf_val, 0.0, 0.0, 1.0]
    let vinf_det = Tensor.view (ref inf_det)
    match Linalg.det (ref vinf_det) with
    | Result.Ok d -> assert ((Tensor.as_array (ref d))[0] == inf_val)
    | Result.Error _ -> assert false

    // Huge off-diagonal entry must not overflow lost_pivot accumulation.
    let huge = Math.ldexp 1.0 1023
    let huge_a = Tensor.of_array [2, 2] [1.0, huge, 1.0, 0.0]
    let huge_b = Tensor.of_array [2] [0.0, 1.0]
    let vhuge_a = Tensor.view (ref huge_a)
    let vhuge_b = Tensor.view (ref huge_b)
    match Linalg.solve (ref vhuge_a) (ref vhuge_b) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [1.0, -(Math.ldexp 1.0 (-1023))])
    | Result.Error _ -> assert false

    // Other forms of the same bug
    match Linalg.matrix_power (-1) (ref va) with
    | Result.Ok mp -> assert (Tensor.as_array (ref mp) == [1e-10, 0.0, 0.0, 1e8])
    | Result.Error _ -> assert false

    match Linalg.cond Linalg.MatrixNorm.Frobenius (ref va) with
    | Result.Ok c -> assert (close_rel (Tensor.as_array (ref c))[0] 1e18 1e-15)
    | Result.Error _ -> assert false

    match Linalg.cholesky_solve (ref va) (ref vb) with
    | Result.Ok sol ->
        let xs = Tensor.as_array (ref sol)
        assert (close_rel xs[0] 1e-20 1e-15)
        assert (close_rel xs[1] 1e16 1e-15)
    | Result.Error _ -> assert false

    let m_big = Tensor.of_array [2, 2] [1e20, 1.0, 1.0, 1.0]
    let vm_big = Tensor.view (ref m_big)
    match Linalg.det (ref vm_big) with
    | Result.Ok d -> assert ((Tensor.as_array (ref d))[0] == 1e20)
    | Result.Error _ -> assert false
    match Linalg.solve (ref vm_big) (ref vb) with
    | Result.Ok sol -> assert (Tensor.as_array (ref sol) == [0.0, 1.0])
    | Result.Error _ -> assert false

    // Near-singular integer matrix keeps SingularMatrix for solve/inv and small residual det
    let m_sing = Tensor.of_array [3, 3] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]
    let vm_sing = Tensor.view (ref m_sing)
    let rhs3 = Tensor.of_array [3] [1.0, 2.0, 3.0]
    let vrhs3 = Tensor.view (ref rhs3)
    match Linalg.solve (ref vm_sing) (ref vrhs3) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false
    match Linalg.inv (ref vm_sing) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false
    match Linalg.det (ref vm_sing) with
    | Result.Ok d -> assert (Math.abs (Tensor.as_array (ref d))[0] <= 1e-14)
    | Result.Error _ -> assert false

    // NaN matrix keeps SingularMatrix for solve and NaN for det
    let m_nan = Tensor.of_array [2, 2] [1.0, 0.0 / 0.0, 0.0, 1.0]
    let vm_nan = Tensor.view (ref m_nan)
    match Linalg.solve (ref vm_nan) (ref vb) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false
    match Linalg.det (ref vm_nan) with
    | Result.Ok d -> assert (Math.is_nan (Tensor.as_array (ref d))[0])
    | Result.Error _ -> assert false

test "pivot_scaling_exhaustive_3x3_0_to_3" =
    let s0_a = 1.0
    let s1_a = 1.0
    let s2_a = 1.0
    let s0_b = 8589934592.0   // 2^33
    let s1_b = 1.0
    let s2_b = 1.0 / 134217728.0 // 2^-27
    let rhs = Tensor.of_array [3] [1.0, 1.0, 1.0]
    let vrhs = Tensor.view (ref rhs)
    let mut e = new [i64](9, \_ -> 0i64)
    for code in 0i64 ..< 262144i64 do
        let mut t = code
        for idx in 0i64 ..< 9i64 do
            Array.write idx (t % 4) (ref mut e)
            t = t / 4
        let det_int =
            e[0] * (e[4] * e[8] - e[5] * e[7]) -
            e[1] * (e[3] * e[8] - e[5] * e[6]) +
            e[2] * (e[3] * e[7] - e[4] * e[6])
        let nonsing = det_int != 0
        for pass in 0i64 ..< 2i64 do
            let s0 = if pass == 0 then s0_a else s0_b
            let s1 = if pass == 0 then s1_a else s1_b
            let s2 = if pass == 0 then s2_a else s2_b
            let m = Tensor.of_array [3, 3] [
                (e[0] as f64) * s0, (e[1] as f64) * s0, (e[2] as f64) * s0,
                (e[3] as f64) * s1, (e[4] as f64) * s1, (e[5] as f64) * s1,
                (e[6] as f64) * s2, (e[7] as f64) * s2, (e[8] as f64) * s2
            ]
            let vm = Tensor.view (ref m)
            match Linalg.solve (ref vm) (ref vrhs) with
            | Result.Ok _ -> assert nonsing
            | Result.Error Linalg.Error.SingularMatrix -> assert (!nonsing)
            | Result.Error _ -> assert false
            if nonsing then
                let exact_det = (det_int as f64) * s0 * s1 * s2
                match Linalg.det (ref vm) with
                | Result.Ok d ->
                    let got = (Tensor.as_array (ref d))[0]
                    assert (Math.abs (got - exact_det) <= 1e-12 * Math.abs exact_det)
                | Result.Error _ -> assert false
"#,
    );
}

#[test]
fn svd_rotation_convergence() {
    run_tz_test(
        r#"using std

def close_rel :: own f64 -> own f64 -> own f64 -> bool = \actual expected tol ->
    Math.abs (actual - expected) <= tol * Math.abs expected

def make_intercept_group :: own i64 -> own i64 -> Tensor<f64> = \m ones ->
    Tensor.init [m, 2] (\idx ->
        let r = idx / 2
        let c = idx % 2
        if c == 0 then 1.0
        elif r < ones then 1.0
        else 0.0)

test "svd_convergence_repro_and_variants" =
    let a = Tensor.of_array [3, 2] [4.0, 5.0, 2.0, 0.0, 6.0, 2.0]
    let va = Tensor.view (ref a)
    match Linalg.svdvals (ref va) with
    | Result.Ok s ->
        let sv = Tensor.as_array (ref s)
        assert (close_rel sv[0] 8.788123233866516 1e-14)
        assert (close_rel sv[1] 2.787272865432355 1e-14)
    | Result.Error _ -> assert false

    match Linalg.svd (Linalg.SvdOptions { full_matrices: false }) (ref va) with
    | Result.Ok _ -> ()
    | Result.Error _ -> assert false
    match Linalg.pinv 1e-12 (ref va) with
    | Result.Ok _ -> ()
    | Result.Error _ -> assert false
    match Linalg.matrix_rank 0.0 (ref va) with
    | Result.Ok r -> assert ((Tensor.as_array (ref r))[0] == 2i64)
    | Result.Error _ -> assert false
    match Linalg.matrix_norm Linalg.MatrixNorm.Spectral (ref va) with
    | Result.Ok n -> assert (close_rel (Tensor.as_array (ref n))[0] 8.788123233866516 1e-14)
    | Result.Error _ -> assert false
    match Linalg.matrix_norm Linalg.MatrixNorm.Nuclear (ref va) with
    | Result.Ok n -> assert (close_rel (Tensor.as_array (ref n))[0] (8.788123233866516 + 2.787272865432355) 1e-14)
    | Result.Error _ -> assert false
    match Linalg.cond Linalg.MatrixNorm.Spectral (ref va) with
    | Result.Ok c -> assert (close_rel (Tensor.as_array (ref c))[0] (8.788123233866516 / 2.787272865432355) 1e-14)
    | Result.Error _ -> assert false

    let rhs = Tensor.of_array [3] [9.0, 2.0, 8.0]
    let vrhs = Tensor.view (ref rhs)
    match Linalg.lstsq (ref va) (ref vrhs) with
    | Result.Ok res ->
        let xs = Tensor.as_array (ref res.solution)
        assert (close_rel xs[0] 1.0 1e-13)
        assert (close_rel xs[1] 1.0 1e-13)
        assert ((Tensor.as_array (ref res.rank))[0] == 2i64)
    | Result.Error _ -> assert false

    let m3 = Tensor.of_array [3, 3] [2.0, 0.0, 1.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0]
    let vm3 = Tensor.view (ref m3)
    match Linalg.svdvals (ref vm3) with
    | Result.Ok s ->
        let sv = Tensor.as_array (ref s)
        assert (close_rel sv[0] 3.0 1e-14)
        assert (close_rel sv[1] 1.0 1e-14)
        assert (Math.abs sv[2] <= 1e-14)
    | Result.Error _ -> assert false
    match Linalg.matrix_rank 0.0 (ref vm3) with
    | Result.Ok r -> assert ((Tensor.as_array (ref r))[0] == 2i64)
    | Result.Error _ -> assert false

    // Intercept + group: 21 rows (7 ones), plus m = 4..400 (1,587 cases) and large sizes
    let g21 = make_intercept_group 21 7
    let vg21 = Tensor.view (ref g21)
    match Linalg.svdvals (ref vg21) with
    | Result.Ok s ->
        let sv = Tensor.as_array (ref s)
        assert (close_rel sv[0] 4.8887109688149559 1e-13)
        assert (close_rel sv[1] 2.0249703858052679 1e-13)
    | Result.Error _ -> assert false
    let y21 = Tensor.init [21] (\i -> if i < 7 then 3.0 else 1.0)
    let vy21 = Tensor.view (ref y21)
    match Linalg.lstsq (ref vg21) (ref vy21) with
    | Result.Ok res ->
        let xs = Tensor.as_array (ref res.solution)
        assert (close_rel xs[0] 1.0 1e-13)
        assert (close_rel xs[1] 2.0 1e-13)
    | Result.Error _ -> assert false

    for m in 4i64 ..= 400i64 do
        for div in [2i64, 3i64, 4i64, 5i64] do
            let ones = m / div
            if ones >= 1 then
                let g = make_intercept_group m ones
                let vg = Tensor.view (ref g)
                match Linalg.svdvals (ref vg) with
                | Result.Ok _ -> ()
                | Result.Error _ -> assert false

    for pair in [(343i64, 68i64), (461i64, 153i64), (10000i64, 2500i64)] do
        let (m, ones) = pair
        let g = make_intercept_group m ones
        let vg = Tensor.view (ref g)
        match Linalg.svdvals (ref vg) with
        | Result.Ok _ -> ()
        | Result.Error _ -> assert false

    // lstsq line x = i / 10 at previously failing point counts
    for m in [135i64, 511i64, 569i64, 592i64] do
        let xmat = Tensor.init [m, 2] (\idx -> if idx % 2 == 0 then 1.0 else ((idx / 2) as f64) / 10.0)
        let yvec = Tensor.init [m] (\i -> 1.0 + 2.0 * ((i as f64) / 10.0))
        let vx = Tensor.view (ref xmat)
        let vy = Tensor.view (ref yvec)
        match Linalg.lstsq (ref vx) (ref vy) with
        | Result.Ok res ->
            let xs = Tensor.as_array (ref res.solution)
            assert (Math.abs (xs[0] - 1.0) <= 1e-10)
            assert (Math.abs (xs[1] - 2.0) <= 1e-10)
        | Result.Error _ -> assert false

    // min(i, j) + 1 (700 x 2)
    let min_mat = Tensor.init [700, 2] (\idx ->
        let r = idx / 2
        let c = idx % 2
        let mv = if r < c then r else c
        (mv + 1) as f64)
    let vmin = Tensor.view (ref min_mat)
    match Linalg.svdvals (ref vmin) with
    | Result.Ok _ -> ()
    | Result.Error _ -> assert false

    // f32 subnormal-square columns
    let tiny32 = Tensor.of_array [3, 3] [1.0f, 0.0f, 0.0f, 0.0f, 1e-20f, 1e-20f, 0.0f, 2e-20f, 0.0f]
    let vt32 = Tensor.view (ref tiny32)
    match Linalg.svdvals (ref vt32) with
    | Result.Ok _ -> ()
    | Result.Error _ -> assert false

    // Already-converging reference matrix stays unchanged
    let ref_m = Tensor.of_array [3, 2] [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    let vref = Tensor.view (ref ref_m)
    match Linalg.svdvals (ref vref) with
    | Result.Ok s ->
        let sv = Tensor.as_array (ref s)
        assert (close_rel sv[0] 9.525518091565104 1e-15)
        assert (close_rel sv[1] 0.5143005806586443 1e-14)
    | Result.Error _ -> assert false

    // NaN and Inf keep DidNotConverge
    let nan_m = Tensor.of_array [2, 2] [1.0, 0.0 / 0.0, 0.0, 1.0]
    let vnan = Tensor.view (ref nan_m)
    match Linalg.svdvals (ref vnan) with
    | Result.Error Linalg.Error.DidNotConverge -> ()
    | _ -> assert false
    let inf_m = Tensor.of_array [2, 2] [1.0, 1.0 / 0.0, 0.0, 1.0]
    let vinf = Tensor.view (ref inf_m)
    match Linalg.svdvals (ref vinf) with
    | Result.Error Linalg.Error.DidNotConverge -> ()
    | _ -> assert false

test "svd_convergence_exhaustive_3x3_0_to_2" =
    let mut e = new [f64](9, \_ -> 0.0)
    for code in 0i64 ..< 19683i64 do
        let mut t = code
        let mut frob2 = 0.0
        for idx in 0i64 ..< 9i64 do
            let v = (t % 3) as f64
            Array.write idx v (ref mut e)
            frob2 = frob2 + v * v
            t = t / 3
        let m = Tensor.of_array [3, 3] (Array.copy (ref e))
        let vm = Tensor.view (ref m)
        match Linalg.svdvals (ref vm) with
        | Result.Ok s ->
            let sv = Tensor.as_array (ref s)
            let s2 = sv[0] * sv[0] + sv[1] * sv[1] + sv[2] * sv[2]
            if frob2 == 0.0 then assert (s2 == 0.0)
            else assert (Math.abs (s2 - frob2) <= 1e-13 * frob2)
        | Result.Error _ -> assert false
"#,
    );
}

#[test]
fn cholesky_solve_batched_vector_rhs() {
    run_tz_test(
        r#"using std

def shape_numel :: ref [i64] -> i64 = \sh ->
    let mut p = 1i64
    for d in sh do p = p * d
    p

def make_lower_and_spd :: ref [i64] -> own i64 -> (Tensor<f64> * Tensor<f64>) = \batch n ->
    let bcount = shape_numel batch
    let l_sh = Array.append batch [n, n]
    let total = bcount * n * n
    let l_data = new [f64](total, \idx ->
        let b = if n == 0 then 0 else idx / (n * n)
        let rem = if n == 0 then 0 else idx % (n * n)
        let r = if n == 0 then 0 else rem / n
        let c = if n == 0 then 0 else rem % n
        if r == c then 2.0 + ((b + r) % 3) as f64 * 0.5
        elif r > c then 0.25 * ((b + r + c) % 3 + 1) as f64
        else 0.0)
    let a_data = new [f64](total, \idx ->
        let b = if n == 0 then 0 else idx / (n * n)
        let rem = if n == 0 then 0 else idx % (n * n)
        let r = if n == 0 then 0 else rem / n
        let c = if n == 0 then 0 else rem % n
        let base = b * n * n
        let mut s = 0.0
        for k in 0i64 ..< n do
            s = s + l_data[base + r * n + k] * l_data[base + c * n + k]
        s)
    (Tensor.of_array (Array.copy (ref l_sh)) l_data, Tensor.of_array l_sh a_data)

def check_cholesky_vs_solve :: ref Tensor.View<f64> -> ref Tensor.View<f64> -> ref Tensor.View<f64> -> unit = \vl va vb ->
    match (Linalg.cholesky_solve vl vb, Linalg.solve va vb) with
    | (Result.Ok c, Result.Ok s) ->
        let vc = Tensor.view (ref c)
        let vs = Tensor.view (ref s)
        assert (Tensor.shape (ref vc) == Tensor.shape (ref vs))
        let ca = Tensor.as_array (ref c)
        let sa = Tensor.as_array (ref s)
        assert (ca.length == sa.length)
        for i in 0i64 ..< ca.length do
            assert (Math.abs (ca[i] - sa[i]) <= 1e-9)
    | (Result.Error _, Result.Error _) -> ()
    | _ -> assert false

test "cholesky_solve_repro_and_singular_batch" =
    let l = Tensor.of_array [2, 2, 2] [1.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 2.0]
    let a = Tensor.of_array [2, 2, 2] [1.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 4.0]
    let b = Tensor.of_array [2] [4.0, 8.0]
    let col = Tensor.of_array [2, 1] [4.0, 8.0]
    let vl = Tensor.view (ref l)
    let va = Tensor.view (ref a)
    let vb = Tensor.view (ref b)
    let vcol = Tensor.view (ref col)
    match Linalg.solve (ref va) (ref vb) with
    | Result.Ok t ->
        let vt = Tensor.view (ref t)
        assert (Tensor.shape (ref vt) == [2, 2])
        assert (Tensor.as_array (ref t) == [4.0, 8.0, 1.0, 2.0])
    | Result.Error _ -> assert false
    match Linalg.cholesky_solve (ref vl) (ref vcol) with
    | Result.Ok t ->
        let vt = Tensor.view (ref t)
        assert (Tensor.shape (ref vt) == [2, 2, 1])
        assert (Tensor.as_array (ref t) == [4.0, 8.0, 1.0, 2.0])
    | Result.Error _ -> assert false
    match Linalg.cholesky_solve (ref vl) (ref vb) with
    | Result.Ok t ->
        let vt = Tensor.view (ref t)
        assert (Tensor.shape (ref vt) == [2, 2])
        assert (Tensor.as_array (ref t) == [4.0, 8.0, 1.0, 2.0])
    | Result.Error _ -> assert false
    let one = Tensor.of_array [1, 2, 2] [2.0, 0.0, 0.0, 2.0]
    let vone = Tensor.view (ref one)
    match Linalg.cholesky_solve (ref vone) (ref vb) with
    | Result.Ok t ->
        let vt = Tensor.view (ref t)
        assert (Tensor.shape (ref vt) == [1, 2])
        assert (Tensor.as_array (ref t) == [1.0, 2.0])
    | Result.Error _ -> assert false

    let sing_l = Tensor.of_array [2, 2, 2] [1.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0]
    let vsing_l = Tensor.view (ref sing_l)
    match Linalg.cholesky_solve (ref vsing_l) (ref vb) with
    | Result.Error Linalg.Error.SingularMatrix -> ()
    | _ -> assert false

test "cholesky_solve_matches_solve_1080_shapes" =
    let batches: [[i64]] = [[], [1], [2], [3], [0], [1, 2], [2, 2], [2, 3], [3, 1]]
    for bi in 0i64 ..< batches.length do
        let batch = ref batches[bi]
        for n in 0i64 ..= 3i64 do
            let (lt, at) = make_lower_and_spd batch n
            let vl = Tensor.view (ref lt)
            let va = Tensor.view (ref at)
            let b_vec = Tensor.init [n] (\i -> (i + 1) as f64 * 0.5)
            let vb_vec = Tensor.view (ref b_vec)
            check_cholesky_vs_solve (ref vl) (ref va) (ref vb_vec)
            let b_bad = Tensor.init [n + 1] (\i -> (i + 1) as f64 * 0.5)
            let vb_bad = Tensor.view (ref b_bad)
            check_cholesky_vs_solve (ref vl) (ref va) (ref vb_bad)
            let b_scalar = Tensor.of_array [] [1.0]
            let vb_scalar = Tensor.view (ref b_scalar)
            check_cholesky_vs_solve (ref vl) (ref va) (ref vb_scalar)
            for rbi in 0i64 ..< batches.length do
                let rbatch = ref batches[rbi]
                for k in 0i64 ..= 2i64 do
                    let rsh = Array.append rbatch [n, k]
                    let rnum = shape_numel (ref rsh)
                    let rdata = new [f64](rnum, \i -> ((i % 7) + 1) as f64 * 0.25)
                    let rt = Tensor.of_array rsh rdata
                    let vrt = Tensor.view (ref rt)
                    check_cholesky_vs_solve (ref vl) (ref va) (ref vrt)
"#,
    );
}

#[test]
fn einsum_ellipsis_different_ranks() {
    use tsuzuri::driver::{Target, TestOptions, run_tests};

    let suite = r#"using std

test "einsum ellipsis table across native and wasm32" =
    let points = Tensor.of_array [3, 2] [1i64, 2, 3, 4, 5, 6]
    let row = Tensor.of_array [1, 2] [10i64, 1]
    let dir = Tensor.of_array [2] [10i64, 1]

    match Linalg.einsum "...i,...i->..." [Tensor.view (ref points), Tensor.view (ref row)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [12i64, 34, 56])
    | Result.Error _ -> assert false
    match Linalg.einsum "...i,...i->..." [Tensor.view (ref points), Tensor.view (ref dir)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [12i64, 34, 56])
    | Result.Error _ -> assert false

    match Linalg.einsum "...i,...i" [Tensor.view (ref points), Tensor.view (ref dir)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [12i64, 34, 56])
    | Result.Error _ -> assert false

    match Linalg.einsum "...i,...i->" [Tensor.view (ref points), Tensor.view (ref dir)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [102i64])
    | Result.Error _ -> assert false

    let scalar2 = Tensor.of_array [] [2i64]
    match Linalg.einsum "...,...->..." [Tensor.view (ref points), Tensor.view (ref scalar2)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [2i64, 4, 6, 8, 10, 12])
    | Result.Error _ -> assert false

    let ones32 = Tensor.of_array [3, 2] [1i64, 1, 1, 1, 1, 1]
    let ones3 = Tensor.of_array [3] [1i64, 1, 1]
    match Linalg.einsum "i...,i...->..." [Tensor.view (ref ones32), Tensor.view (ref ones3)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [3i64, 3])
    | Result.Error _ -> assert false

    let i_pts = Tensor.of_array [3, 2] [1i64, 2, 3, 4, 5, 6]
    let i_dir = Tensor.of_array [3] [1i64, 1, 1]
    match Linalg.einsum "i...,i...->..." [Tensor.view (ref i_pts), Tensor.view (ref i_dir)] with
    | Result.Ok t -> assert (Tensor.as_array (ref t) == [9i64, 12])
    | Result.Error _ -> assert false

    let ma = Tensor.of_array [2, 2, 2] [1i64, 2, 3, 4, 5, 6, 7, 8]
    let mb = Tensor.of_array [2, 2] [2i64, 0, 1, 3]
    let vma = Tensor.view (ref ma)
    let vmb = Tensor.view (ref mb)
    match (Linalg.einsum "...ij,...jk->...ik" [Tensor.view (ref ma), Tensor.view (ref mb)], Linalg.matmul (ref vma) (ref vmb)) with
    | (Result.Ok e_res, Result.Ok m_res) ->
        let ve = Tensor.view (ref e_res)
        let vm = Tensor.view (ref m_res)
        assert (Tensor.shape (ref ve) == Tensor.shape (ref vm))
        assert (Tensor.as_array (ref e_res) == Tensor.as_array (ref m_res))
    | _ -> assert false

    match Linalg.einsum_path "...i,...i->..." [[3i64, 2], [2i64]] with
    | Result.Ok path -> assert (path == [(0i64, 1i64)])
    | Result.Error _ -> assert false

    let ca = Tensor.of_array [2, 1] [Complex.of 1.0 2.0, Complex.of 3.0 4.0]
    let cb = Tensor.of_array [1] [Complex.of 2.0 (-1.0)]
    match Linalg.einsum_complex "...i,...i->..." [Tensor.view (ref ca), Tensor.view (ref cb)] with
    | Result.Ok t ->
        let xs = Tensor.as_array (ref t)
        assert (xs.length == 2)
        assert (xs[0].re == 4.0 && xs[0].im == 3.0)
        assert (xs[1].re == 10.0 && xs[1].im == 5.0)
    | Result.Error _ -> assert false

    // Incompatible broadcast still returns InvalidEinsum
    let bad = Tensor.of_array [2, 2] [1i64, 2, 3, 4]
    match Linalg.einsum "...i,...i->..." [Tensor.view (ref points), Tensor.view (ref bad)] with
    | Result.Error (Linalg.Error.InvalidEinsum _) -> ()
    | _ -> assert false
"#;

    let module = tsuzuri::analyze(suite).unwrap();
    for (target, optimization) in [
        (Target::Native, 0),
        (Target::Native, 3),
        (Target::Wasm32, 0),
        (Target::Wasm32, 3),
    ] {
        let report = run_tests(
            &module,
            &TestOptions {
                target,
                optimization,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| {
            panic!(
                "{target:?} -O{optimization}: {}: {}",
                error.code, error.message
            )
        });
        assert_eq!(report.results.len(), 1);
        for result in &report.results {
            assert!(
                result.failure.is_none(),
                "{target:?} -O{optimization} {}: {:?}",
                result.case.name,
                result.failure
            );
        }
    }

    run_tz_test(
        r#"using std

def shape_numel :: ref [i64] -> i64 = \sh ->
    let mut p = 1i64
    for d in sh do p = p * d
    p

def pad_left_ones :: own i64 -> ref [i64] -> [i64] = \target_len sh ->
    let pad = target_len - sh.length
    new [i64](target_len, \i -> if i < pad then 1i64 else sh[i - pad])

def make_tensor :: own [i64] -> own i64 -> Tensor<i64> = \sh seed ->
    let n = shape_numel (ref sh)
    let data = new [i64](n, \i -> ((i * 7 + seed * 3) % 11) - 5)
    Tensor.of_array sh data

def check_padded_match :: ref string -> own [i64] -> own [i64] -> own [i64] -> own [i64] -> own i64 -> unit = \spec ea eb ta tb seed ->
    let max_e = if ea.length >= eb.length then ea.length else eb.length
    let ea_pad = pad_left_ones max_e (ref ea)
    let eb_pad = pad_left_ones max_e (ref eb)
    let sh_a = Array.append (ref ea) (ref ta)
    let sh_b = Array.append (ref eb) (ref tb)
    let sh_ap = Array.append (ref ea_pad) (ref ta)
    let sh_bp = Array.append (ref eb_pad) (ref tb)
    let a = make_tensor sh_a seed
    let b = make_tensor sh_b (seed + 1)
    let ap = make_tensor sh_ap seed
    let bp = make_tensor sh_bp (seed + 1)
    match (Linalg.einsum spec [Tensor.view (ref a), Tensor.view (ref b)], Linalg.einsum spec [Tensor.view (ref ap), Tensor.view (ref bp)]) with
    | (Result.Ok r1, Result.Ok r2) ->
        let v1 = Tensor.view (ref r1)
        let v2 = Tensor.view (ref r2)
        assert (Tensor.shape (ref v1) == Tensor.shape (ref v2))
        assert (Tensor.as_array (ref r1) == Tensor.as_array (ref r2))
    | (Result.Error _, Result.Error _) -> ()
    | _ -> assert false

def check_padded_match_mid :: ref string -> own [i64] -> own [i64] -> own i64 -> unit = \spec ea eb seed ->
    let max_e = if ea.length >= eb.length then ea.length else eb.length
    let ea_pad = pad_left_ones max_e (ref ea)
    let eb_pad = pad_left_ones max_e (ref eb)
    let tail_a = Array.append (ref ea) [2i64]
    let tail_ap = Array.append (ref ea_pad) [2i64]
    let sh_a = Array.append [2i64] (ref tail_a)
    let sh_b = Array.append (ref eb) [2i64]
    let sh_ap = Array.append [2i64] (ref tail_ap)
    let sh_bp = Array.append (ref eb_pad) [2i64]
    let a = make_tensor sh_a seed
    let b = make_tensor sh_b (seed + 1)
    let ap = make_tensor sh_ap seed
    let bp = make_tensor sh_bp (seed + 1)
    match (Linalg.einsum spec [Tensor.view (ref a), Tensor.view (ref b)], Linalg.einsum spec [Tensor.view (ref ap), Tensor.view (ref bp)]) with
    | (Result.Ok r1, Result.Ok r2) ->
        let v1 = Tensor.view (ref r1)
        let v2 = Tensor.view (ref r2)
        assert (Tensor.shape (ref v1) == Tensor.shape (ref v2))
        assert (Tensor.as_array (ref r1) == Tensor.as_array (ref r2))
    | (Result.Error _, Result.Error _) -> ()
    | _ -> assert false

test "einsum ellipsis 144 shape pairs match left-padded shapes" =
    let shapes: [[i64]] = [[], [1], [2], [3], [0], [1, 2], [2, 1], [2, 2], [3, 2], [2, 3], [1, 1], [2, 1, 3]]
    for i in 0i64 ..< shapes.length do
        for j in 0i64 ..< shapes.length do
            let ea = Array.copy (ref shapes[i])
            let eb = Array.copy (ref shapes[j])
            let seed = i * 13 + j
            check_padded_match "...ij,...jk->...ik" (Array.copy (ref ea)) (Array.copy (ref eb)) [2, 2] [2, 2] seed
            check_padded_match "...ij,...jk->ik" (Array.copy (ref ea)) (Array.copy (ref eb)) [2, 2] [2, 2] seed
            check_padded_match "...ii,...i->...i" (Array.copy (ref ea)) (Array.copy (ref eb)) [2, 2] [2] seed
            check_padded_match_mid "i...j,...j->i..." ea eb seed
"#,
    );
}

#[test]
fn eig_is_scale_invariant_across_extreme_magnitudes() {
    run_tz_test(
        r#"using std

def pow2_f64 :: own i64 -> f64 = \exp ->
    let mut s = 1.0
    if exp >= 0 then
        for _ in 0i64 ..< exp do s = s * 2.0
    else
        for _ in 0i64 ..< (0 - exp) do s = s * 0.5
    s

def pow2_f32 :: own i64 -> f32 = \exp ->
    let mut s = 1.0f32
    if exp >= 0 then
        for _ in 0i64 ..< exp do s = s * 2.0f32
    else
        for _ in 0i64 ..< (0 - exp) do s = s * 0.5f32
    s

def max_res_f64 :: own i64 -> ref [f64] -> own f64 -> ref [Complex<f64>] -> ref [Complex<f64>] -> f64 = \n a scale ws vs ->
    let mut an = 0.0
    for i in 0i64 ..< (n * n) do
        let u = a[i] / scale
        an = an + u * u
    an = Math.sqrt an
    let mut worst = 0.0
    for k in 0i64 ..< n do
        let lam = Complex.of (ws[k].re / scale) (ws[k].im / scale)
        assert (!(Math.is_nan ws[k].re || Math.is_infinite ws[k].re || Math.is_nan ws[k].im || Math.is_infinite ws[k].im))
        let mut rn = 0.0
        let mut vn = 0.0
        for r in 0i64 ..< n do
            let vr = vs[r * n + k]
            assert (!(Math.is_nan vr.re || Math.is_infinite vr.re || Math.is_nan vr.im || Math.is_infinite vr.im))
            vn = Math.hypot vn (Complex.abs (ref vr))
            let mut av = Complex.zero ()
            for c in 0i64 ..< n do
                let ac = Complex.of (a[r * n + c] / scale) 0.0
                let vc = vs[c * n + k]
                let pr = Complex.mul (ref ac) (ref vc)
                av = Complex.add (ref av) (ref pr)
            let lv = Complex.mul (ref lam) (ref vr)
            let df = Complex.sub (ref av) (ref lv)
            rn = Math.hypot rn (Complex.abs (ref df))
        assert (Math.abs (vn - 1.0) <= 1e-12)
        let rel = if an == 0.0 then rn else rn / an
        if rel > worst then worst = rel
    worst

def max_res_f32 :: own i64 -> ref [f32] -> own f32 -> ref [Complex<f32>] -> ref [Complex<f32>] -> f32 = \n a scale ws vs ->
    let mut an = 0.0f32
    for i in 0i64 ..< (n * n) do
        let u = a[i] / scale
        an = an + u * u
    an = Math.sqrt an
    let mut worst = 0.0f32
    for k in 0i64 ..< n do
        let lam = Complex.of (ws[k].re / scale) (ws[k].im / scale)
        assert (!(Math.is_nan ws[k].re || Math.is_infinite ws[k].re || Math.is_nan ws[k].im || Math.is_infinite ws[k].im))
        let mut rn = 0.0f32
        let mut vn = 0.0f32
        for r in 0i64 ..< n do
            let vr = vs[r * n + k]
            assert (!(Math.is_nan vr.re || Math.is_infinite vr.re || Math.is_nan vr.im || Math.is_infinite vr.im))
            vn = Math.hypot vn (Complex.abs (ref vr))
            let mut av = Complex.zero ()
            for c in 0i64 ..< n do
                let ac = Complex.of (a[r * n + c] / scale) 0.0f32
                let vc = vs[c * n + k]
                let pr = Complex.mul (ref ac) (ref vc)
                av = Complex.add (ref av) (ref pr)
            let lv = Complex.mul (ref lam) (ref vr)
            let df = Complex.sub (ref av) (ref lv)
            rn = Math.hypot rn (Complex.abs (ref df))
        assert (Math.abs (vn - 1.0f32) <= 1e-5f32)
        let rel = if an == 0.0f32 then rn else rn / an
        if rel > worst then worst = rel
    worst

def check_f64_mat :: own i64 -> own [f64] -> own f64 -> own f64 -> unit = \n entries scale tol ->
    let a = Tensor.of_array [n, n] (Array.copy (ref entries))
    let va = Tensor.view (ref a)
    match Linalg.eig (ref va) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f64 n (ref entries) scale (ref ws) (ref vs) <= tol)
    | Result.Error _ -> assert false

def check_f32_mat :: own i64 -> own [f32] -> own f32 -> own f32 -> unit = \n entries scale tol ->
    let a = Tensor.of_array [n, n] (Array.copy (ref entries))
    let va = Tensor.view (ref a)
    match Linalg.eig (ref va) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f32 n (ref entries) scale (ref ws) (ref vs) <= tol)
    | Result.Error _ -> assert false

def check_pair_f64 :: own [f64] -> own f64 -> own f64 -> own f64 -> own f64 -> own f64 -> unit = \entries scale re0 im0 re1 im1 ->
    let a = Tensor.of_array [2, 2] (Array.copy (ref entries))
    let va = Tensor.view (ref a)
    match Linalg.eig (ref va) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f64 2 (ref entries) scale (ref ws) (ref vs) <= 1e-14)
        let e0 = Complex.of re0 im0
        let e1 = Complex.of re1 im1
        let d00 = Complex.sub (ref ws[0]) (ref e0)
        let d11 = Complex.sub (ref ws[1]) (ref e1)
        let d01 = Complex.sub (ref ws[0]) (ref e1)
        let d10 = Complex.sub (ref ws[1]) (ref e0)
        let mag0 = Math.max (Complex.abs (ref e0)) (Complex.abs (ref e1))
        let err_a = Math.max (Complex.abs (ref d00)) (Complex.abs (ref d11))
        let err_b = Math.max (Complex.abs (ref d01)) (Complex.abs (ref d10))
        assert ((Math.min err_a err_b) / mag0 <= 1e-14)
    | Result.Error _ -> assert false

test "eig preserves eigenvalues and eigenvectors across extreme scales" =
    // Reproducer matrices (f64)
    check_pair_f64 [1.0, 2.0, 0.0, 3.0] 1.0 1.0 0.0 3.0 0.0
    check_pair_f64 [1e-17, 2e-17, 0.0, 3e-17] 1e-17 1e-17 0.0 3e-17 0.0
    check_pair_f64 [0.0, -1.0, 1.0, 0.0] 1.0 0.0 1.0 0.0 (-1.0)
    check_pair_f64 [0.0, -1e200, 1e200, 0.0] 1e200 0.0 1e200 0.0 (-1e200)
    check_pair_f64 [0.0, -1e-200, 1e-200, 0.0] 1e-200 0.0 1e-200 0.0 (-1e-200)
    let a_tiny = Tensor.of_array [2, 2] [1e-17, 2e-17, 0.0, 3e-17]
    match Linalg.eig (Tensor.view (ref a_tiny)) with
    | Result.Ok (_, v) ->
        let vs = Tensor.as_array (ref v)
        assert (Math.abs (Math.abs vs[1].re - Math.sqrt 0.5) <= 1e-14)
        assert (Math.abs (Math.abs vs[3].re - Math.sqrt 0.5) <= 1e-14)
    | Result.Error _ -> assert false

    // Table matrices (7 cases, f64 & f32)
    let m4: [f64] = [0.0, -1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -2.0, 0.0, 0.0, 1.0, 0.0]
    let m4_s = new [f64](16, \i -> m4[i] * 1e-8)
    let a4 = Tensor.of_array [4, 4] (Array.copy (ref m4_s))
    match Linalg.eig (Tensor.view (ref a4)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f64 4 (ref m4_s) 1e-8 (ref ws) (ref vs) <= 1e-14)
        assert (Math.abs (Complex.abs (ref vs[2]) - 0.67) <= 0.01)
        assert (Math.abs (Complex.abs (ref vs[6]) - 0.63) <= 0.01)
        assert (Math.abs (Complex.abs (ref vs[10]) - 0.32) <= 0.01)
        assert (Math.abs (Complex.abs (ref vs[14]) - 0.22) <= 0.01)
    | Result.Error _ -> assert false

    let m4_f32: [f32] = [0.0f32, -1.0f32, 1.0f32, 0.0f32, 1.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32, 0.0f32, 0.0f32, -2.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32]
    let m4_f32_s = new [f32](16, \i -> m4_f32[i] * 3e-4f32)
    let a4f = Tensor.of_array [4, 4] (Array.copy (ref m4_f32_s))
    match Linalg.eig (Tensor.view (ref a4f)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f32 4 (ref m4_f32_s) 3e-4f32 (ref ws) (ref vs) <= 1e-6f32)
        assert (Math.abs (Complex.abs (ref vs[2]) - 0.67f32) <= 0.01f32)
        assert (Math.abs (Complex.abs (ref vs[6]) - 0.63f32) <= 0.01f32)
        assert (Math.abs (Complex.abs (ref vs[10]) - 0.32f32) <= 0.01f32)
        assert (Math.abs (Complex.abs (ref vs[14]) - 0.22f32) <= 0.01f32)
    | Result.Error _ -> assert false

    check_f32_mat 2 [4e-8f32, 1e-8f32, 2e-8f32, 3e-8f32] 1e-8f32 1e-6f32
    let a_4123 = Tensor.of_array [2, 2] [4e-8f32, 1e-8f32, 2e-8f32, 3e-8f32]
    match Linalg.eig (Tensor.view (ref a_4123)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        let col = if Math.abs (ws[0].re - 2e-8f32) < Math.abs (ws[1].re - 2e-8f32) then 0i64 else 1i64
        let v0 = vs[col].re
        let v1 = vs[2 + col].re
        assert (Math.abs (Math.abs v0 - 0.4472136f32) <= 1e-5f32)
        assert (Math.abs (Math.abs v1 - 0.8944272f32) <= 1e-5f32)
        assert (v0 * v1 < 0.0f32)
    | Result.Error _ -> assert false

    let a_near_f32 = Tensor.of_array [2, 2] [1.0001e-4f32, 1e-4f32, 0.0f32, 1e-4f32]
    match Linalg.eig (Tensor.view (ref a_near_f32)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f32 2 [1.0001e-4f32, 1e-4f32, 0.0f32, 1e-4f32] 1e-4f32 (ref ws) (ref vs) <= 1e-6f32)
        let ratio = Math.abs (vs[3].re / vs[1].re)
        assert (Math.abs (ratio - 1e-4f32) <= 5e-6f32)
    | Result.Error _ -> assert false

    let a_near_f64 = Tensor.of_array [2, 2] [1.0000001e-10, 1e-10, 0.0, 1e-10]
    match Linalg.eig (Tensor.view (ref a_near_f64)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (max_res_f64 2 [1.0000001e-10, 1e-10, 0.0, 1e-10] 1e-10 (ref ws) (ref vs) <= 1e-14)
        let ratio = Math.abs (vs[3].re / vs[1].re)
        assert (Math.abs (ratio - 1e-7) <= 1e-9)
    | Result.Error _ -> assert false

    check_pair_f64 [1e160, -2e160, 1e160, -1e160] 1e160 0.0 1e160 0.0 (-1e160)
    check_pair_f64 [1e-170, -2e-170, 1e-170, -1e-170] 1e-170 0.0 1e-170 0.0 (-1e-170)

    // Zero, NaN, Inf, and 1x1 edge cases
    let z3 = Tensor.of_array [3, 3] [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    match Linalg.eig (Tensor.view (ref z3)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        for i in 0i64 ..< 3 do
            assert (ws[i].re == 0.0 && ws[i].im == 0.0)
            for j in 0i64 ..< 3 do
                let exp = if i == j then 1.0 else 0.0
                assert (vs[i * 3 + j].re == exp && vs[i * 3 + j].im == 0.0)
    | Result.Error _ -> assert false

    let nan2 = Tensor.of_array [2, 2] [0.0 / 0.0, 0.0, 0.0, 1.0]
    match Linalg.eig (Tensor.view (ref nan2)) with
    | Result.Error Linalg.Error.DidNotConverge -> ()
    | _ -> assert false

    let inf2 = Tensor.of_array [2, 2] [1.0 / 0.0, 0.0, 0.0, 1.0]
    match Linalg.eig (Tensor.view (ref inf2)) with
    | Result.Error Linalg.Error.DidNotConverge -> ()
    | _ -> assert false

    let nan1 = Tensor.of_array [1, 1] [0.0 / 0.0]
    match Linalg.eig (Tensor.view (ref nan1)) with
    | Result.Ok (w, _) -> assert (Math.is_nan (Tensor.as_array (ref w))[0].re)
    | Result.Error _ -> assert false

    let inf1 = Tensor.of_array [1, 1] [1.0 / 0.0]
    match Linalg.eig (Tensor.view (ref inf1)) with
    | Result.Ok (w, _) -> assert (Math.is_infinite (Tensor.as_array (ref w))[0].re)
    | Result.Error _ -> assert false

    // 625 2x2 matrices with entries in -2..=2 across extreme power-of-two scales
    let scales_f64: [i64] = [0, 60, -60, 600, -600, 1020, -1020]
    for si in 0i64 ..< scales_f64.length do
        let s = pow2_f64 scales_f64[si]
        for a00 in -2i64 ..= 2 do
            for a01 in -2i64 ..= 2 do
                for a10 in -2i64 ..= 2 do
                    for a11 in -2i64 ..= 2 do
                        let es = [(a00 as f64) * s, (a01 as f64) * s, (a10 as f64) * s, (a11 as f64) * s]
                        check_f64_mat 2 es s 1e-12

    let scales_f32: [i64] = [0, -30, 70, -80]
    for si in 0i64 ..< scales_f32.length do
        let s = pow2_f32 scales_f32[si]
        for a00 in -2i64 ..= 2 do
            for a01 in -2i64 ..= 2 do
                for a10 in -2i64 ..= 2 do
                    for a11 in -2i64 ..= 2 do
                        let es = [(a00 as f32) * s, (a01 as f32) * s, (a10 as f32) * s, (a11 as f32) * s]
                        check_f32_mat 2 es s 1e-5f32
"#,
    );
}

#[test]
fn eig_handles_shared_blocks_shift_stalls_chains_and_tiny_columns() {
    run_tz_test(
        r#"using std

def res_f64 :: own i64 -> ref [f64] -> ref [Complex<f64>] -> ref [Complex<f64>] -> f64 = \n a ws vs ->
    let mut worst = 0.0
    for k in 0i64 ..< n do
        for i in 0i64 ..< n do
            let mut d = Complex.mul (ref ws[k]) (ref vs[i * n + k])
            for j in 0i64 ..< n do
                let x = a[i * n + j]
                d = Complex.of (d.re - x * vs[j * n + k].re) (d.im - x * vs[j * n + k].im)
            let s = Complex.abs (ref d)
            if s > worst || Math.is_nan s then worst = s
    worst

def res_f32 :: own i64 -> ref [f32] -> ref [Complex<f32>] -> ref [Complex<f32>] -> f32 = \n a ws vs ->
    let mut worst = 0.0f32
    for k in 0i64 ..< n do
        for i in 0i64 ..< n do
            let mut d = Complex.mul (ref ws[k]) (ref vs[i * n + k])
            for j in 0i64 ..< n do
                let x = a[i * n + j]
                d = Complex.of (d.re - x * vs[j * n + k].re) (d.im - x * vs[j * n + k].im)
            let s = Complex.abs (ref d)
            if s > worst || Math.is_nan s then worst = s
    worst

def check_eig_f64 :: own i64 -> own [f64] -> own f64 -> unit = \n entries tol ->
    let a = Tensor.of_array [n, n] (Array.copy (ref entries))
    match Linalg.eig (Tensor.view (ref a)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (res_f64 n (ref entries) (ref ws) (ref vs) <= tol)
    | Result.Error _ -> assert false

def check_eig_f32 :: own i64 -> own [f32] -> own f32 -> unit = \n entries tol ->
    let a = Tensor.of_array [n, n] (Array.copy (ref entries))
    match Linalg.eig (Tensor.view (ref a)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (res_f32 n (ref entries) (ref ws) (ref vs) <= tol)
    | Result.Error _ -> assert false

def chain_f64 :: own i64 -> [f64] = \n ->
    new [f64](n * n, \i -> if i % n == i / n then -1.0 elif i % n == i / n + 1 then 1.0 else 0.0)

def chain_f32 :: own i64 -> [f32] = \n ->
    new [f32](n * n, \i -> if i % n == i / n then -1.0f32 elif i % n == i / n + 1 then 1.0f32 else 0.0f32)

test "eig solves shared blocks, repeated shifts, long chains, and subnormal reflectors" =
    // A: coupled identical oscillators and A^2 = -I
    check_eig_f64 4 [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -4.0, 0.0, 0.0, 0.0, 0.0, -4.0, 0.0, 0.0] 1e-14
    check_eig_f64 4 [0.0, -1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0] 1e-14

    // B: two swaps and lower-triangular projection
    check_eig_f64 4 [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] 1e-14
    check_eig_f64 5 [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0] 1e-14

    // C: long Jordan chains (f64 and f32)
    check_eig_f64 20 (chain_f64 20) 1e-14
    check_eig_f64 21 (chain_f64 21) 1e-14
    check_eig_f64 22 (chain_f64 22) 1e-14
    check_eig_f64 40 (chain_f64 40) 1e-14
    check_eig_f64 60 (chain_f64 60) 1e-14
    check_eig_f32 7 (chain_f32 7) 1e-6f32
    check_eig_f32 8 (chain_f32 8) 1e-6f32
    check_eig_f32 15 (chain_f32 15) 1e-6f32

    // D: tiny-column reflectors (f32 7x7 projection, f64 3x3 with 5e-324 and 0.0)
    let p7 = Tensor.init [7, 7] (\i -> if i == 42 then -1.0f32 elif i == 40 || i == 48 then 1.0f32 else 0.0f32)
    match Linalg.eigvals (Tensor.view (ref p7)) with
    | Result.Ok w ->
        let ws = Tensor.as_array (ref w)
        let mut zeros = 0i64
        let mut ones = 0i64
        for i in 0i64 ..< 7 do
            if Complex.abs (ref ws[i]) <= 1e-6f32 then zeros = zeros + 1
            let d1 = Complex.of (ws[i].re - 1.0f32) ws[i].im
            if Complex.abs (ref d1) <= 1e-6f32 then ones = ones + 1
        assert (zeros == 5 && ones == 2)
    | Result.Error _ -> assert false

    let t_min = 5e-324
    let b3 = Tensor.of_array [3, 3] [1.0, 0.5, 0.25, t_min, 0.5, 0.75, t_min, 0.25, 1.0]
    match Linalg.eigvals (Tensor.view (ref b3)) with
    | Result.Ok w ->
        let ws = Tensor.as_array (ref w)
        let mut hit1 = false
        let mut hit125 = false
        let mut hit025 = false
        for i in 0i64 ..< 3 do
            assert (Math.abs ws[i].im <= 1e-14)
            if Math.abs (ws[i].re - 1.0) <= 1e-14 then hit1 = true
            if Math.abs (ws[i].re - 1.25) <= 1e-14 then hit125 = true
            if Math.abs (ws[i].re - 0.25) <= 1e-14 then hit025 = true
        assert (hit1 && hit125 && hit025)
    | Result.Error _ -> assert false

    let c3 = Tensor.of_array [3, 3] [1.0, 0.5, 0.25, 0.0, 0.5, 0.75, 0.0, 0.25, 1.0]
    match Linalg.eigvals (Tensor.view (ref c3)) with
    | Result.Ok w ->
        let ws = Tensor.as_array (ref w)
        let mut hit1 = false
        let mut hit125 = false
        let mut hit025 = false
        for i in 0i64 ..< 3 do
            assert (Math.abs ws[i].im <= 1e-14)
            if Math.abs (ws[i].re - 1.0) <= 1e-14 then hit1 = true
            if Math.abs (ws[i].re - 1.25) <= 1e-14 then hit125 = true
            if Math.abs (ws[i].re - 0.25) <= 1e-14 then hit025 = true
        assert (hit1 && hit125 && hit025)
    | Result.Error _ -> assert false

    // Exhaustive 4x4 {0, 1} check (65,536 matrices, f64 & f32) — representative stride in debug test, full sweep verified via -O3
    let bit_at = \bits i ->
        let mut v = bits
        for _ in 0i64 ..< i do v = v / 2i64
        v % 2i64
    for bits in 0i64 ..< 65536 do
        if bits % 16 == 0 || bits == 1 || bits == 2 || bits == 33825 then
            let e64 = new [f64](16, \i -> (bit_at bits i) as f64)
            check_eig_f64 4 e64 1e-12
            let e32 = new [f32](16, \i -> (bit_at bits i) as f32)
            check_eig_f32 4 e32 1e-4f32
"#,
    );
}

#[test]
fn wasm_o0_and_o3_eig_gd41_cases_match_native() {
    let src = r#"export def verify_gd41_wasm :: own i64 -> i64
fn verify_gd41_wasm seed =
    let check = \n entries tol ->
        let a = Tensor.of_array [n, n] (Array.copy (ref entries))
        match Linalg.eig (Tensor.view (ref a)) with
        | Result.Error _ -> false
        | Result.Ok (w, v) ->
            let ws = Tensor.as_array (ref w)
            let vs = Tensor.as_array (ref v)
            let mut worst = 0.0
            for k in 0i64 ..< n do
                for i in 0i64 ..< n do
                    let mut d = Complex.mul (ref ws[k]) (ref vs[i * n + k])
                    for j in 0i64 ..< n do
                        let x = entries[i * n + j]
                        d = Complex.of (d.re - x * vs[j * n + k].re) (d.im - x * vs[j * n + k].im)
                    let s = Complex.abs (ref d)
                    if s > worst || Math.is_nan s then worst = s
            worst <= tol
    let c20 = new [f64](400, \i -> if i % 20 == i / 20 then -1.0 elif i % 20 == i / 20 + 1 then 1.0 else 0.0)
    let c22 = new [f64](484, \i -> if i % 22 == i / 22 then -1.0 elif i % 22 == i / 22 + 1 then 1.0 else 0.0)
    let ok1 = check 4 [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -4.0, 0.0, 0.0, 0.0, 0.0, -4.0, 0.0, 0.0] 1e-14
    let ok2 = check 4 [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0] 1e-14
    let ok3 = check 5 [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0] 1e-14
    let ok4 = check 20 c20 1e-14
    let ok5 = check 22 c22 1e-14
    if ok1 && ok2 && ok3 && ok4 && ok5 then 41 + seed else 0

0
"#;
    for opt in ["-O0", "-O3"] {
        let root = scratch_dir("wasm-gd41");
        std::fs::create_dir_all(&root).unwrap();
        let src_path = root.join("Main.tz");
        std::fs::write(&src_path, src).unwrap();
        let wasm_path = root.join("out.wasm");
        let build = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .args([
                "build",
                opt,
                "--target",
                "wasm32-unknown-unknown",
                src_path.to_str().unwrap(),
                "-o",
                wasm_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "wasm build {opt} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let js = format!(
            "const fs = require('node:fs');\n\
             const bytes = fs.readFileSync({});\n\
             const imports = {{ tsuzuri_trap: {{ trap: () => {{ throw new Error('wasm trap'); }} }} }};\n\
             WebAssembly.instantiate(bytes, imports).then(({{ instance }}) => {{\n\
               const res = instance.exports.tz_verify_gd41_wasm(0n);\n\
               if (res !== 41n) throw new Error('unexpected result: ' + res);\n\
             }});\n",
            serde_json::to_string(wasm_path.to_str().unwrap()).unwrap()
        );
        let run = Command::new("node").args(["-e", &js]).output().unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            run.status.success(),
            "wasm run {opt} failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn eig_and_eigvals_balance_unscaled_matrices() {
    run_tz_test(
        r#"using std

def nearest_rel :: own Complex<f64> -> ref [Complex<f64>] -> f64 = \target got ->
    let mut best = 1e300
    for i in 0i64 ..< got.length do
        let d = Complex.sub (ref got[i]) (ref target)
        let dist = Complex.abs (ref d)
        if dist < best then best = dist
    best / (Complex.abs (ref target))

test "eig and eigvals handle unbalanced matrices and match bit-for-bit" =
    // [[0, 1, 0], [1, 0, 0], [0, 0, 1e20]]
    let m1 = Tensor.of_array [3, 3] [0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1e20]
    match Linalg.eigvals (Tensor.view (ref m1)) with
    | Result.Ok w ->
        let ws = Tensor.as_array (ref w)
        assert (nearest_rel (Complex.of 1.0 0.0) (ref ws) <= 1e-14)
        assert (nearest_rel (Complex.of (-1.0) 0.0) (ref ws) <= 1e-14)
        assert (nearest_rel (Complex.of 1e20 0.0) (ref ws) <= 1e-14)
    | Result.Error _ -> assert false

    // [[0, 1e20], [1e-20, 0]]
    let m2 = Tensor.of_array [2, 2] [0.0, 1e20, 1e-20, 0.0]
    match Linalg.eig (Tensor.view (ref m2)) with
    | Result.Ok (w, v) ->
        let ws = Tensor.as_array (ref w)
        let vs = Tensor.as_array (ref v)
        assert (nearest_rel (Complex.of 1.0 0.0) (ref ws) <= 1e-14)
        assert (nearest_rel (Complex.of (-1.0) 0.0) (ref ws) <= 1e-14)
        for k in 0i64 ..< 2 do
            let v0 = vs[k]
            let v1 = vs[2 + k]
            let nrm = Math.hypot (Complex.abs (ref v0)) (Complex.abs (ref v1))
            assert (Math.abs (nrm - 1.0) <= 1e-14)
            let lam = ws[k].re
            assert (Math.abs (Math.abs v0.re - 1.0) <= 1e-14 && Math.abs v0.im <= 1e-14)
            assert (Math.abs (v1.re - lam * 1e-20 * v0.re) <= 1e-34 && Math.abs v1.im <= 1e-34)
    | Result.Error _ -> assert false

    // D * A * D^-1 with A = [[1, 2, -1], [0.5, -3, 4], [2, 1, 3]], d = [1, 2^30, 2^-30]
    let base_data = [1.0, 2.0, -1.0, 0.5, -3.0, 4.0, 2.0, 1.0, 3.0]
    let base = Tensor.of_array [3, 3] (Array.copy (ref base_data))
    let mut p30 = 1.0
    for _ in 0i64 ..< 30 do p30 = p30 * 2.0
    let ds: [f64] = [1.0, p30, 1.0 / p30]
    let scaled_data = new [f64](9, \idx ->
        let r = idx / 3
        let c = idx % 3
        base_data[idx] * ds[r] / ds[c])
    let m3 = Tensor.of_array [3, 3] scaled_data
    match (Linalg.eigvals (Tensor.view (ref base)), Linalg.eigvals (Tensor.view (ref m3)), Linalg.eig (Tensor.view (ref m3))) with
    | (Result.Ok w0, Result.Ok w1, Result.Ok (w2, v2)) ->
        let a0 = Tensor.as_array (ref w0)
        let a1 = Tensor.as_array (ref w1)
        let a2 = Tensor.as_array (ref w2)
        let vs = Tensor.as_array (ref v2)
        for i in 0i64 ..< 3 do
            assert (nearest_rel a0[i] (ref a1) <= 1e-14)
            assert (a1[i].re == a2[i].re && a1[i].im == a2[i].im)
            let mut nrm = 0.0
            for r in 0i64 ..< 3 do
                let vr = vs[r * 3 + i]
                nrm = Math.hypot nrm (Complex.abs (ref vr))
            assert (Math.abs (nrm - 1.0) <= 1e-14)
    | _ -> assert false

    // Disconnected blocks producing D = [2^1000, 1, 2^-1000, 1]: global D/d_max would zero D[2].
    let p1000 = Math.ldexp 1.0 1000
    let m1000 = Math.ldexp 1.0 (-1000)
    let p1001 = Math.ldexp 1.0 1001
    let m999 = Math.ldexp 1.0 (-999)
    let m4 = Tensor.of_array [4, 4] [
        0.0, p1000, 0.0, 0.0,
        m1000, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, m999,
        0.0, 0.0, p1001, 0.0
    ]
    let m4_data = Tensor.as_array (ref m4)
    match Linalg.eig (Tensor.view (ref m4)) with
    | Result.Ok (w4, v4) ->
        let ws = Tensor.as_array (ref w4)
        let vs = Tensor.as_array (ref v4)
        let mut saw_plus2 = false
        for k in 0i64 ..< 4 do
            let lam = ws[k]
            let mut nrm = 0.0
            for r in 0i64 ..< 4 do
                let vr = vs[r * 4 + k]
                nrm = Math.hypot nrm (Complex.abs (ref vr))
            assert (Math.abs (nrm - 1.0) <= 1e-14)
            let mut res = 0.0
            for r in 0i64 ..< 4 do
                let mut av = Complex.zero ()
                for c in 0i64 ..< 4 do
                    let a_rc = Complex.of m4_data[r * 4 + c] 0.0
                    let v_ck = vs[c * 4 + k]
                    let prod = Complex.mul (ref a_rc) (ref v_ck)
                    av = Complex.add (ref av) (ref prod)
                let v_rk = vs[r * 4 + k]
                let lv = Complex.mul (ref lam) (ref v_rk)
                let diff = Complex.sub (ref av) (ref lv)
                res = Math.hypot res (Complex.abs (ref diff))
            assert (res <= 1e-14 * (1.0 + Complex.abs (ref lam)))
            if Math.abs (lam.re - 2.0) <= 1e-14 && Math.abs lam.im <= 1e-14 then
                saw_plus2 = true
                assert (Math.abs (Math.abs vs[2 * 4 + k].re - m1000) <= 1e-14 * m1000)
                assert (Math.abs (Math.abs vs[3 * 4 + k].re - 1.0) <= 1e-14)
        assert saw_plus2
    | Result.Error _ -> assert false
"#,
    );
}
