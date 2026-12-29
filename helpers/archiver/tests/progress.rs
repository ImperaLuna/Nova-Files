#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test setup should fail loudly"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use nova_files::{Archiver, Extracting, Flow, Recipe};
use nova_files_archives_api::Packing;
use nova_files_test_folder::TestFolder;

const LARGE: u64 = 0x40_0000;
const LARGE_FOR_SEVEN: u64 = LARGE * 5;
const QUICK: u8 = 1;
const SLOW: u8 = 9;

fn seven() -> PathBuf {
    nova_files::seven_on(std::env::var_os("PATH").as_deref())
        .expect("these tests need 7-Zip (7zz or 7z) on PATH")
}

fn archiver() -> Archiver {
    Archiver::at(PathBuf::from(env!("CARGO_BIN_EXE_nova-files-archiver"))).with_seven(Some(seven()))
}

fn with_large(name: &str, size: u64) -> (TestFolder, PathBuf) {
    let folder = TestFolder::new(&format!("archiver-progress-{name}"));
    let mut state = 7_u64;
    let noise: Vec<u8> = (0..size / 8)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        })
        .collect();
    let large = folder.path().join("large.bin");
    fs::write(&large, noise).unwrap();
    fs::create_dir(folder.path().join("into")).unwrap();
    (folder, large)
}

fn hear(told: &mut Vec<u64>) -> impl FnMut(Extracting) -> Flow + '_ {
    |extracting| {
        if let Extracting::Bytes(bytes) | Extracting::Entry(bytes) = extracting {
            told.push(bytes);
        }
        Flow::Go
    }
}

fn assert_steady(told: &[u64], large: &Path, what: &str) {
    let size = fs::metadata(large).unwrap().len();
    assert_eq!(told.iter().sum::<u64>(), size, "{what}: {told:?}");
    assert!(
        told.iter().all(|&bytes| bytes <= size / 2),
        "{what} told most of the file at once: {told:?}"
    );
}

fn compress(large: &Path, archive: &Path, (packing, level): (Packing, u8)) {
    let recipe = Recipe {
        packing,
        level,
        password: None,
    };
    let mut told = Vec::new();
    archiver()
        .compress(&[large.to_path_buf()], archive, &recipe, hear(&mut told))
        .unwrap();
    assert_steady(&told, large, &format!("compressing {packing:?}"));
}

fn extract(archive: &Path, into: &Path, what: &str) {
    let mut told = Vec::new();
    archiver()
        .extract(archive, into, None, hear(&mut told))
        .unwrap();
    assert_steady(
        &told,
        &into.join("large.bin"),
        &format!("extracting {what}"),
    );
}

fn there_and_back(name: &str, packing: Packing) {
    let (folder, large) = with_large(name, LARGE);
    let archive = folder.path().join(name);
    compress(&large, &archive, (packing, QUICK));
    extract(&archive, &folder.path().join("into"), name);
}

#[test]
fn a_large_file_moves_the_bar_in_a_deflate_zip() {
    there_and_back("a.zip", Packing::ZipDeflate);
}

#[test]
fn a_large_file_moves_the_bar_in_a_zstd_zip() {
    there_and_back("a.zip", Packing::ZipZstd);
}

#[test]
fn a_large_file_moves_the_bar_in_a_tar_zst() {
    there_and_back("a.tar.zst", Packing::TarZstd);
}

#[test]
fn a_large_file_moves_the_bar_in_a_tar_gz() {
    there_and_back("a.tar.gz", Packing::TarGzip);
}

#[test]
fn a_large_file_moves_the_bar_in_a_tar_xz() {
    there_and_back("a.tar.xz", Packing::TarXz);
}

#[test]
fn a_large_file_moves_the_bar_going_into_a_7z() {
    let (folder, large) = with_large("into-7z", LARGE_FOR_SEVEN);
    compress(
        &large,
        &folder.path().join("a.7z"),
        (Packing::SevenZip, SLOW),
    );
}

#[test]
fn a_large_file_moves_the_bar_coming_out_of_a_7z() {
    let (folder, large) = with_large("out-of-7z", LARGE);
    let archive = folder.path().join("a.7z");
    let made = Command::new(seven())
        .args(["a", "-t7z", "-m0=PPMd"])
        .args([&archive, &large])
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(made.success());
    extract(&archive, &folder.path().join("into"), "a slow 7z");
}
