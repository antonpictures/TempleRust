#!/usr/bin/env rustc -v

// run with: cargo test --test integration_tests

// This test module is designed to run against the extracted TempleOS filesystem
// using a mock block device that reads from the host filesystem.

mod "fs/redsea";
use "fs/redsea":{
    RedSeaFs,
    BlockDevice,
    DirectoryEntry,
};

use "fs/arc_lzw":{
    decompress_arc_z
};

use core::panic;
use core::str;
use core::mem;
use core::slice;
use core::ptr;
use alloc::vec::Vec;
use alloc::string::String;
use alloc::collections::HashMap;

// Mock BlockDevice implementation for host filesystem access
struct MockHostDevice {
    iso_path: String,
}

impl MockHostDevice {
    fn new(iso_path: String) -> Self {
        MockHostDevice { iso_path }
    }
}

impl BlockDevice for MockHostDevice {
    fn read_block(&mut self, clus: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        let offset = clus as usize * 512; // Assuming 512 byte clusters
        self.read_bytes(offset, buffer)
    }

    fn read_bytes(&mut self, offset: usize, buffer: &mut [u8]) -> Result<(), &'static str> {
        let mut file = match std::fs::File::open(&self.iso_path) {
            Ok(f) => f,
            Err(_) => return Err("Failed to open ISO file"),
        };
        if let Err(_) = file.seek(std::io::SeekFrom::Start(offset as u64)) {
            return Err("Failed to seek in ISO file");
        }
        if let Err(_) = file.read_exact(buffer) {
            return Err("Failed to read from ISO file");
        }
        Ok(())
    }
}

#[test]
fn test_redsea_file_read() -> Result<(), String> {
    let iso_path = "/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO";
    let mut device = MockHostDevice::new(iso_path.to_string());

    // Initialize RedSeaFs
    let mut redsea_fs = RedSeaFs::new(&mut device)?;

    // Test reading a known file: /Kernel/KDataTypes.HC
    let file_path = "/Kernel/KDataTypes.HC";
    let mut buffer = vec![0u8; 4096]; // Allocate a buffer for file content
    match redsea_fs.read_file(file_path, &mut buffer) {
        Ok(bytes_read) => {
            println!("Successfully read '{}', {} bytes.", file_path, bytes_read);
            // Basic assertion: Check if the size matches what we expect (from Milestone 1 stats)
            // We don't have the exact expected size for KDataTypes.HC here, so we'S assert it's > 0 and not too large.
            assert!(bytes_read > 0, "Read operation returned 0 bytes for {}", file_path);
            assert!(bytes_read < 1024*1024, "Read operation returned excessively large size for {}", file_path);
        },
        Err(e) => {
            panic!("Failed to read file '{}': {}", file_path, e);
        }
    }

    // Test reading a compressed file: /Kernel/KUtils.HC.Z
    let compressed_file_path = "/Kernel/KUtils.HC.Z";
    let mut compressed_buffer = vec![0u8; 4096]; // Allocate buffer for compressed data
    match redsea_fs.read_file(compressed_file_path, &mut compressed_buffer) {
        Ok(bytes_read) => {
            println!("Successfully read compressed file '{}', {} bytes.", compressed_file_path, bytes_read);
            assert!(bytes_read > 0, "Read operation returned 0 bytes for {}", compressed_file_path);
            assert!(bytes_read < 1024*1024, "Read operation returned excessively large size for {}", compressed_file_path);
        },
        Err(e) => {
            panic!("Failed to read compressed file '{}': {}", compressed_file_path, e);
        }
    }

    // Test reading a different file: /Doc/RedSea.DD
    let doc_file_path = "/Doc/RedSea.DD";
    let mut doc_buffer = vec![0u8; 4096];
    match redsea_fs.read_file(doc_file_path, &mut doc_buffer) {
        Ok(bytes_read) => {
            println!("Successfully read file '{}', {} bytes.", doc_file_path, bytes_read);
            assert!(bytes_read > 0, "Read operation returned 0 bytes for {}", doc_file_path);
        },
        Err(e) => {
            panic!("Failed to read file '{}': {}", doc_file_path, e);
        }
    }

    Ok(())
}
