//! Pure-Rust spreadsheet core shared by the `oxcel` Ruby extension and native test suites.

/// MS-OFFCRYPTO (Agile and Standard AES) decryption support for password-protected workbooks.
pub mod crypto;
/// Structured error types returned across the `oxcel-core` boundary.
pub mod error;
/// Pure-Rust OOXML worksheet column and cell number-format metadata extraction.
pub mod formats;
/// Pure-Rust workbook opening, ZIP preflight safety checks, and merge-range helpers.
pub mod reader;
/// Pure-Rust XLSX template expansion, formula shifting, and OOXML part rewriting.
pub mod template;
/// Shared Excel value normalization policy and OOXML `ST_Xstring` codec.
pub mod value;

#[cfg(test)]
mod fuzz_tests;
