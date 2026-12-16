use std::{fs, path::Path as FsPath};

#[test]
fn board_page_has_flow_view_steps_and_css() {
    let web = FsPath::new(env!("CARGO_MANIFEST_DIR")).join("web");
    let board = fs::read_to_string(web.join("board.html")).unwrap();

    assert!(board.contains("function flowView(c)"), "board.html must define flowView(c)");
    let card_fn = &board[board.find("function card(c)").expect("function card(c) missing")..];
    let card_end = card_fn.find("\nfunction ").unwrap_or(card_fn.len());
    let card_body = &card_fn[..card_end];
    assert!(card_body.contains("if (!c.session) k.append(intentView(c), flowView(c))"), "card(c) must show the intent strip, then flowView(c), when !c.session");
    let intent_fn = &board[board.find("function intentView(c)").expect("intentView(c) missing")..board.find("function flowView(c)").unwrap()];
    for step in ["'Intent'", "'Skills'", "'Model'"] {
        assert!(intent_fn.contains(step), "intentView missing {step}");
    }

    let flow_fn = &board[board.find("function flowView(c)").unwrap()..board.find("function card(c)").unwrap()];
    let mut pos = 0usize;
    for step in ["'Brief'", "'Build'", "'Check'", "'Round'", "'Look'", "'Merge'"] {
        let idx = flow_fn[pos..].find(step).unwrap_or_else(|| panic!("flowView missing {step} in order"));
        pos += idx + step.len();
    }
    assert!(flow_fn.contains("setAttribute('aria-current', 'step')"), "flowView must set aria-current=\"step\"");

    let style = &board[board.find("<style>").unwrap()..board.find("</style>").unwrap()];
    assert!(style.contains(".flow{"), "board.html CSS must define .flow");
    let flow_css: String = style.lines().filter(|l| l.contains(".flow")).collect::<Vec<_>>().join("\n");
    let has_hex = flow_css.as_bytes().windows(4).any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit));
    assert!(!has_hex, "flow CSS must use CSS variables from ui.css, not hex colours");
}
