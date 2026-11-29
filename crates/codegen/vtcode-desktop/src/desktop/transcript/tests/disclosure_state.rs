//! Reader-owned disclosure state survives streaming re-projection.

use super::*;

#[test]
fn streaming_updates_keep_open_command_and_output_disclosures() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    transcript.set_command("1", "echo one\necho two\necho three\necho four");
    transcript.toggle_tool("1");
    transcript.toggle_tool_command("1");
    transcript.toggle_tool_output("1");
    let _initial_layout = transcript.take_layout_changes();

    // A live status/output event re-projects the same id with fresh content.
    transcript.upsert(item(1, "tool", "running\n\nmore output"));

    let row = transcript.get(0).unwrap();
    assert!(row.expanded, "row disclosure survives");
    assert!(row.command_expanded, "the full command stays open while it streams");
    assert!(row.output_expanded, "the output view stays open while it streams");
    assert_eq!(row.text, "running\n\nmore output", "new content still lands");
}
