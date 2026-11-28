//! Apple's LP64 LAPACK interface, including support for macOS versions before 13.3.

use super::{ResidualRows, sparse_lu};
use std::ffi::c_char;

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn dgetrf_(
        m: *const i32,
        n: *const i32,
        a: *mut f64,
        lda: *const i32,
        ipiv: *mut i32,
        info: *mut i32,
    ) -> i32;
    fn dgetrs_(
        trans: *const c_char,
        n: *const i32,
        nrhs: *const i32,
        a: *const f64,
        lda: *const i32,
        ipiv: *const i32,
        b: *mut f64,
        ldb: *const i32,
        info: *mut i32,
    ) -> i32;
}

pub(super) struct Factor {
    n: i32,
    columns: Vec<f64>,
    pivots: Vec<i32>,
    row_scales: Vec<f64>,
}

impl Factor {
    pub(super) fn new(rows: &ResidualRows, maxima: &[f64]) -> Option<Self> {
        let size = maxima.len();
        let n = i32::try_from(size).ok()?;
        assert!(n > 0 && rows.offsets.len() == size + 1);
        // Use powers of two so row equilibration preserves the significands.
        let row_scales: Vec<_> = maxima
            .iter()
            .map(|max| {
                f64::from_bits(max.to_bits() & f64::INFINITY.to_bits()).max(f64::MIN_POSITIVE)
            })
            .collect();
        let mut columns = vec![0.0; size * size];
        for (row, &scale) in row_scales.iter().enumerate() {
            for &(column, a) in &rows.entries[rows.offsets[row]..rows.offsets[row + 1]] {
                columns[column * size + row] = a / scale;
            }
        }
        let mut pivots = vec![0; size];
        let mut info = 0;
        // SAFETY: LAPACK receives a writable n×n column-major matrix and n pivots.
        unsafe {
            dgetrf_(
                &n,
                &n,
                columns.as_mut_ptr(),
                &n,
                pivots.as_mut_ptr(),
                &mut info,
            );
        }
        if info != 0 {
            return None;
        }
        let mut normalized_maxima: Vec<_> = maxima
            .iter()
            .zip(&row_scales)
            .map(|(max, scale)| max / scale)
            .collect();
        for (index, &pivot) in pivots.iter().enumerate() {
            normalized_maxima.swap(index, (pivot - 1) as usize);
            let diagonal = columns[index * size + index];
            if !diagonal.is_finite() || diagonal.abs() <= f64::EPSILON * normalized_maxima[index] {
                return None;
            }
        }
        Some(Self {
            n,
            columns,
            pivots,
            row_scales,
        })
    }

    pub(super) fn sparse(&self) -> Option<sparse_lu::Factor> {
        let size = self.row_scales.len();
        let swaps: Vec<_> = self
            .pivots
            .iter()
            .map(|&pivot| (pivot - 1) as usize)
            .collect();
        sparse_lu::Factor::new(&swaps, &self.row_scales, |row, column| {
            self.columns[column * size + row]
        })
    }

    pub(super) fn solve(&self, rhs: &mut [f64]) -> bool {
        assert_eq!(rhs.len(), self.row_scales.len());
        for (value, scale) in rhs.iter_mut().zip(&self.row_scales) {
            *value /= scale;
        }
        let mut info = 0;
        // SAFETY: DGETRS reads the factor and pivot array produced by DGETRF,
        // and writes just the n elements of this single right-hand side.
        unsafe {
            dgetrs_(
                &('N' as c_char),
                &self.n,
                &1,
                self.columns.as_ptr(),
                &self.n,
                self.pivots.as_ptr(),
                rhs.as_mut_ptr(),
                &self.n,
                &mut info,
            );
        }
        info == 0
    }
}
