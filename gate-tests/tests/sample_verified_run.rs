//! Port of the golden-sample check that lived at the end of verify.sh:
//! `python3 -m engine.verify_chain --replay ... --scars ... --strict`.

#[path = "../../src/crypto.rs"]
mod crypto;
#[path = "../../src/bin/engine_protocol.rs"]
mod engine_protocol;
#[path = "../../src/bin/engine_replay.rs"]
mod engine_replay;
#[path = "../../src/bin/engine_verify_chain.rs"]
mod engine_verify_chain;

#[test]
fn sample_verified_run() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (ok, _replay, _scars, _healed, errors) = engine_verify_chain::verify_all(
        &root.join("examples/sample_verified_run/replay.jsonl"),
        &root.join("examples/sample_verified_run/scars.jsonl"),
        true,
    );
    assert!(ok, "golden sample failed: {:?}", errors);
}
