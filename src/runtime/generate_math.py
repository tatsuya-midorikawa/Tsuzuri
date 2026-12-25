"""Generate portable math IR from pinned musl sources, retaining license notices."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

CLANG_VERSION = "22.1.8"
directory = Path(__file__).resolve().parent


def check_tool_version(tool, tool_name, env_var, pattern, search_all, allow_mismatch):
    resolved = shutil.which(tool) or tool
    try:
        result = subprocess.run([tool, "--version"], capture_output=True, text=True)
    except OSError as error:
        print(f"generate_math.py: failed to run {tool} --version: {error}", file=sys.stderr)
        sys.exit(1)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        print(f"generate_math.py: {tool} --version failed ({result.returncode}): {detail}", file=sys.stderr)
        sys.exit(1)
    output = result.stdout or result.stderr
    lines = output.splitlines()
    if search_all:
        found_line = next((line.strip() for line in lines if "LLVM version" in line), lines[0].strip() if lines else "")
        haystack = output
    else:
        found_line = lines[0].strip() if lines else ""
        haystack = found_line
    is_apple = bool(re.search(r"\bApple\s+(?:clang|LLVM)\b", found_line))
    match = re.search(pattern, haystack)
    version = None if is_apple or not match else match.group(1)
    if version != CLANG_VERSION:
        article = "an" if tool_name.startswith("l") else "a"
        message = (
            f'generate_math.py: expected {tool_name} {CLANG_VERSION}, found "{found_line}" ({resolved}); '
            f"set {env_var} to {article} {tool_name} {CLANG_VERSION} or pass --allow-clang-mismatch"
        )
        if allow_mismatch:
            print(f"warning: {message}", file=sys.stderr)
        else:
            print(message, file=sys.stderr)
            sys.exit(1)


def check_numeric_ident(numeric_path, numeric, allow_mismatch):
    expected_ident = f"clang version {CLANG_VERSION}"
    idents = re.findall(r'^!\d+ = !\{!"([^"]*clang version[^"]*)"\}$', numeric, flags=re.M)
    if idents != [expected_ident]:
        found = ", ".join(f'"{item}"' for item in idents) if idents else "none"
        message = (
            f'generate_math.py: expected numeric.ll ident "{expected_ident}", found {found} ({numeric_path}); '
            "regenerate numeric.ll with generate.py or pass --allow-clang-mismatch"
        )
        if allow_mismatch:
            print(f"warning: {message}", file=sys.stderr)
        else:
            print(message, file=sys.stderr)
            sys.exit(1)


def generate_ir(clang, linker, numeric):
    operations = "sin cos tan asin acos atan atan2 exp exp2 log log2 log10 pow cbrt hypot".split()
    support = "__sin __cos __tan __rem_pio2 __rem_pio2_large __sindf __cosdf __tandf __rem_pio2f scalbn floor scalbnf floorf".split()
    support += [f"__math_{operation}{suffix}" for operation in ["xflow", "uflow", "oflow", "divzero", "invalid"] for suffix in ["", "f"]]
    support += "exp_data exp2f_data log_data log2_data logf_data log2f_data pow_data powf_data".split()
    sources = [name + suffix for name in operations for suffix in ["", "f"]] + support
    renames = {name + suffix: f"tsuzuri_math_{name}_f{bits}" for name in operations + ["sqrt", "fabs", "floor", "scalbn"] for suffix, bits in [("", 64), ("f", 32)]}
    renames["atan2"] = "tsuzuri_math_original_atan2_f64"
    for name in support:
        if name.startswith("__"):
            renames[name] = "tsuzuri_math_" + name.lstrip("_")
    for name in ["__exp_data", "__exp2f_data", "__log_data", "__log2_data", "__logf_data", "__log2f_data", "__pow_log_data", "__powf_log2_data"]:
        renames[name] = "tsuzuri_math_" + name.lstrip("_")
    flags = ["--target=x86_64-unknown-linux-gnu", "-std=c11", "-O1", "-ffreestanding", "-fno-builtin", "-fno-stack-protector", "-fno-fast-math", "-ffp-contract=off", "-fno-math-errno", "-fexcess-precision=standard", "-fvisibility=hidden", "-U__FP_FAST_FMA", "-U__FP_FAST_FMAF", "-I" + str(directory / "math-include"), "-I" + str(directory / "musl")]
    flags += [f"-D{source}={target}" for source, target in renames.items()]
    with tempfile.TemporaryDirectory(prefix="tsuzuri-math-") as temporary:
        objects = []
        for source in [directory / "math.c", directory / "math_ext.c"] + [directory / "musl" / f"{name}.c" for name in sources]:
            output = Path(temporary) / (source.stem + ".bc")
            subprocess.run([clang, *flags, "-emit-llvm", "-c", str(source), "-o", str(output)], check=True)
            objects.append(str(output))
        text = subprocess.run([linker, "-S", *objects, "-o", "-"], check=True, capture_output=True, text=True).stdout
    text = re.sub(r"^(source_filename|target |!llvm\.|; ModuleID).*?\n", "", text, flags=re.M)
    text = re.sub(r' "target-[^"]+"="[^"]*"', "", text)
    text = re.sub(r" captures\([^)]*\)", "", text)
    text = re.sub(r" range\([^)]*\)", "", text)
    text = re.sub(r" initializes\(\([^)]*\)\)", "", text)
    for annotation in [" dead_on_unwind", " writable", " nocreateundeforpoison"]:
        text = text.replace(annotation, "")
    text = re.sub(r", target_mem\d+: [a-z]+", "", text)
    text = re.sub(r"declare void @llvm\.lifetime\.(start|end)\.p0\(ptr\)", r"declare void @llvm.lifetime.\1.p0(i64 immarg, ptr)", text)
    text = re.sub(r"call void @llvm\.lifetime\.(start|end)\.p0\(ptr ", r"call void @llvm.lifetime.\1.p0(i64 -1, ptr ", text)
    text = text.replace("getelementptr inbounds nuw", "getelementptr inbounds").replace("getelementptr nuw", "getelementptr")
    text = text.replace("or disjoint", "or").replace("zext nneg", "zext")
    text = re.sub(r"trunc (?:nuw |nsw )+", "trunc ", text)
    text = text.replace("define hidden ", "define internal ").replace("hidden constant", "internal constant")
    text = re.sub(
        r'^(!\d+ = !\{!")(?![^"]*Apple )[^"]*clang version (\d+\.\d+\.\d+)[^"]*("\})$',
        r'\1clang version \2\3',
        text,
        flags=re.M,
    )
    attribute_offset = max(map(int, re.findall(r"#(\d+)", numeric)), default=-1) + 1
    metadata_offset = max(map(int, re.findall(r"!(\d+)", numeric)), default=-1) + 1
    text = re.sub(r"#(\d+)", lambda match: "#" + str(int(match[1]) + attribute_offset), text)
    text = re.sub(r"!(\d+)", lambda match: "!" + str(int(match[1]) + metadata_offset), text)
    if re.search(r"\b(fast|reassoc|contract|afn|nnan|ninf|x86_fp80)\b|llvm\.fmuladd|llvm\.fma\.", text):
        raise RuntimeError("math IR uses unsupported precision or floating-point flags")
    external = re.findall(r"^declare [^@]*@([^ (]+)", text, re.M)
    if any(not name.startswith("llvm.") for name in external):
        raise RuntimeError(f"math runtime has unresolved external dependencies: {external}")
    subprocess.run([clang, "--target=x86_64-unknown-linux-gnu", "-Wno-override-module", "-x", "ir", "-c", "-", "-o", os.devnull], input=text, text=True, check=True)
    return "; Generated from math.c and musl 1.2.5 by generate_math.py. Do not edit.\n" + text


def check_file(path, expected):
    expected_bytes = expected.encode("utf-8")
    try:
        actual_bytes = path.read_bytes()
    except FileNotFoundError:
        print(f"generate_math.py: {path} does not exist", file=sys.stderr)
        return False
    if actual_bytes == expected_bytes:
        return True
    actual_lines = actual_bytes.splitlines(keepends=True)
    expected_lines = expected_bytes.splitlines(keepends=True)
    limit = min(len(actual_lines), len(expected_lines))
    line_no = limit + 1
    actual_line = actual_lines[limit] if len(actual_lines) > limit else None
    expected_line = expected_lines[limit] if len(expected_lines) > limit else None
    for index in range(limit):
        if actual_lines[index] != expected_lines[index]:
            line_no = index + 1
            actual_line = actual_lines[index]
            expected_line = expected_lines[index]
            break

    def show(line):
        return "<EOF>" if line is None else repr(line.decode("utf-8", errors="replace"))

    print(
        f"generate_math.py: {path}:{line_no} differs\n"
        f"  expected: {show(expected_line)}\n"
        f"  actual:   {show(actual_line)}",
        file=sys.stderr,
    )
    return False


def main():
    parser = argparse.ArgumentParser(description="Regenerate or check math.ll.")
    parser.add_argument("--check", action="store_true", help="compare generated output without writing files")
    parser.add_argument("--allow-clang-mismatch", action="store_true", help="warn instead of failing on tool or ident version mismatch")
    args = parser.parse_args()

    clang = os.environ.get("TSUZURI_CLANG", "clang")
    linker = os.environ.get("TSUZURI_LLVM_LINK", "llvm-link")
    check_tool_version(clang, "clang", "TSUZURI_CLANG", r"clang version (\d+\.\d+\.\d+)(?![0-9A-Za-z])", False, args.allow_clang_mismatch)
    check_tool_version(linker, "llvm-link", "TSUZURI_LLVM_LINK", r"LLVM version (\d+\.\d+\.\d+)(?![0-9A-Za-z])", True, args.allow_clang_mismatch)

    numeric_path = directory / "numeric.ll"
    try:
        numeric = numeric_path.read_text(encoding="utf-8")
    except FileNotFoundError:
        print(f"generate_math.py: {numeric_path} does not exist; run generate.py first", file=sys.stderr)
        sys.exit(1)
    check_numeric_ident(numeric_path, numeric, args.allow_clang_mismatch)

    ir_text = generate_ir(clang, linker, numeric)
    math_path = directory / "math.ll"
    if args.check:
        if not check_file(math_path, ir_text):
            sys.exit(1)
        print("generate_math.py: math.ll is up to date")
        return
    math_path.write_bytes(ir_text.encode("utf-8"))


if __name__ == "__main__":
    main()