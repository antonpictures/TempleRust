//! Verifies DolDoc parser on REAL tricky patterns from Doc/DolDocOverview.DD.

#[path = "../src/doldoc.rs"]
mod doldoc;

use doldoc::{DocParser, DocNode, MAX_NODES};

fn test_case(title: &str, input: &str) {
    println!("\n=== TEST: {} ===", title);
    println!("SOURCE: {:?}", input);
    let mut parser = DocParser::new(input);
    let mut nodes = [DocNode::Text(""); MAX_NODES];
    let count = parser.parse_all(&mut nodes);
    println!("TOTAL NODES: {}", count);
    for i in 0..count {
        println!("  [{:02}] {:?}", i, nodes[i]);
    }
}

fn main() {
    // REAL patterns lifted from Doc/DolDocOverview.DD
    test_case(
        "REAL: $FG,2$$$$FG$ -> literal $",
        "In a document, commands are bracketed with '$FG,2$$$$FG$'s."
    );
    test_case(
        "REAL: $FG,2$$ID,2$$$FG$",
        "$FG,2$$ID,2$$$FG$ indents 2 columns."
    );
    test_case(
        "REAL: $WW,1$$FG,5$$TX+CX",
        "$WW,1$$FG,5$$TX+CX,\"DolDoc Overview\"$$FG$"
    );
    test_case(
        "simple $$ literal + Price",
        "Price: $$5.  Not a command."
    );
    test_case(
        "$FG reset vs $FG,5 / $FG,BLUE",
        "Normal $FG,5$Colored$FG$ Normal Again $FG,BLUE$Blue$FG$ Normal"
    );
    test_case(
        "LK link target + closing $",
        "See $LK,\"RS_ATTR_DIR\",A=\"MN:RS_ATTR_DIR\"$ for details.  Next text."
    );
    test_case(
        "LK no aux",
        "See $LK,\"::/Doc/HelpIndex.DD\"$ or $LK,\"CDocEntry\",A=\"MN:CDocEntry\"$."
    );
    test_case(
        "Tabs and braces preserved",
        "U32 char_bmp_filename[8]=\n{0x0000000, 0x03FF73FB, 0xEFFFFFFF, 0x2FFFFFFF};\nU8 name[38];\t//Comment"
    );
}
