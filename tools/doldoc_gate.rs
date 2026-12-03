//! Milestone 3 Gate 1 Test: Runs DolDoc parser on extracted_templeos/Doc/RedSea.DD
//! Prints node count and the first 20 nodes to compare against source.

use std::fs;

#[path = "../src/doldoc.rs"]
mod doldoc;

use doldoc::{DocParser, DocNode, MAX_NODES};

fn main() {
    let path = "extracted_templeos/Doc/RedSea.DD";
    let content = fs::read_to_string(path).expect("read RedSea.DD");

    println!("================ DOL_DOC PARSER GATE 1 ================");
    println!("Document: {}", path);
    println!("Source length: {} bytes", content.len());

    let mut parser = DocParser::new(&content);
    let mut nodes = [DocNode::Text(""); MAX_NODES];
    let count = parser.parse_all(&mut nodes);

    println!("Total nodes parsed: {}", count);
    println!("First 20 parsed nodes:");
    println!("--------------------------------------------------------");
    for i in 20..count.min(40) {
        println!("[{:02}] {:?}", i, nodes[i]);
    }
    println!("========================================================");
}
