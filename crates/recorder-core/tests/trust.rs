#[test]
fn about_page_states_the_trust_promises_and_has_no_network() {
    let html = include_str!("../../../ui/index.html");
    let css = include_str!("../../../ui/styles.css");
    let lowered = html.to_ascii_lowercase();
    let script = include_str!("../../../ui/app.js");
    assert!(html.contains("Your recording stays with you"));
    assert!(html.contains("Only you can see it, and it's saved only to your computer."));
    assert!(html.contains("Works fully offline. The only internet connection is a check for updates; recordings never leave your computer."));
    assert!(!html.contains("never connects to the internet"));
    assert!(html.contains("It only records while the light is red. Click Pause or Stop anytime."));
    assert!(html.contains("No sound, only your screens."));
    assert!(html.contains("You decide if and when to share the file."));
    assert!(!html.contains("data-tab=\"privacy\""));
    assert!(html.contains("src=\"app.js\""));
    assert!(!lowered.contains("http://"));
    assert!(!lowered.contains("https://"));
    assert!(!lowered.contains("fetch("));
    assert!(!script.to_ascii_lowercase().contains("fetch("));
    assert!(!script.to_ascii_lowercase().contains("xmlhttprequest"));
    assert!(!script.to_ascii_lowercase().contains("websocket"));
    assert!(!script.to_ascii_lowercase().contains("http://"));
    assert!(!script.to_ascii_lowercase().contains("https://"));
    assert!(!css.to_ascii_lowercase().contains("http://"));
    assert!(!css.to_ascii_lowercase().contains("https://"));
}
