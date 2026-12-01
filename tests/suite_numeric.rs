// Consolidated numeric primitives, SIMD, Matrix, Tensor, FFT, Polynomial, and Linalg integration suite.
#[path = "bounds_checks.rs"]
mod bounds_checks;
pub(crate) mod common;
#[path = "complex.rs"]
mod complex;
#[path = "decimal_fast_path.rs"]
mod decimal_fast_path;
#[path = "f16_hardware.rs"]
mod f16_hardware;
#[path = "fft.rs"]
mod fft;
#[path = "fixed_point.rs"]
mod fixed_point;
#[path = "integer_ranges.rs"]
mod integer_ranges;
#[path = "integer_wrapping.rs"]
mod integer_wrapping;
#[path = "integers.rs"]
mod integers;
#[path = "linalg.rs"]
mod linalg;
#[path = "math.rs"]
mod math;
#[path = "matrix.rs"]
mod matrix;
#[path = "matrix_views.rs"]
mod matrix_views;
#[path = "overflow_report.rs"]
mod overflow_report;
#[path = "polynomial.rs"]
mod polynomial;
#[path = "python_tensor_interop.rs"]
mod python_tensor_interop;
#[path = "random_distributions.rs"]
mod random_distributions;
#[path = "rational.rs"]
mod rational;
#[path = "simd.rs"]
mod simd;
#[path = "tensor.rs"]
mod tensor;
#[path = "tensor_accel.rs"]
mod tensor_accel;
#[path = "tensor_codec.rs"]
mod tensor_codec;
#[path = "tensor_ops.rs"]
mod tensor_ops;
#[path = "tensor_stats.rs"]
mod tensor_stats;
#[path = "tensor_ufunc.rs"]
mod tensor_ufunc;
