use spectate_chat::{LinkRun, split_links};

#[test]
fn a_plain_url_in_a_sentence_becomes_one_link() {
    assert_eq!(
        split_links("watch https://twitch.tv/foo later"),
        vec![
            LinkRun::Text("watch "),
            LinkRun::Link("https://twitch.tv/foo"),
            LinkRun::Text(" later"),
        ]
    );
}

#[test]
fn a_url_at_the_end_of_a_sentence_keeps_the_full_stop_as_text() {
    assert_eq!(
        split_links("go to https://twitch.tv/foo."),
        vec![
            LinkRun::Text("go to "),
            LinkRun::Link("https://twitch.tv/foo"),
            LinkRun::Text("."),
        ]
    );
}

#[test]
fn a_url_inside_brackets_keeps_both_brackets_as_text() {
    assert_eq!(
        split_links("(https://twitch.tv/foo)"),
        vec![
            LinkRun::Text("("),
            LinkRun::Link("https://twitch.tv/foo"),
            LinkRun::Text(")"),
        ]
    );
}

#[test]
fn two_urls_in_one_message_give_two_links() {
    assert_eq!(
        split_links("https://a.tv and https://b.tv/clip"),
        vec![
            LinkRun::Link("https://a.tv"),
            LinkRun::Text(" and "),
            LinkRun::Link("https://b.tv/clip"),
        ]
    );
}

#[test]
fn an_ftp_run_stays_text() {
    assert_eq!(
        split_links("ftp://files.example.com/clip"),
        vec![LinkRun::Text("ftp://files.example.com/clip")]
    );
}

// The row resolves a message into text and emote fragments, and the splitter
// runs on each text fragment. A link must never be stitched across an emote,
// so a URL cut by one leaves both halves as text.
#[test]
fn a_url_cut_across_an_emote_boundary_stays_text() {
    assert_eq!(
        split_links("https://twi"),
        vec![LinkRun::Text("https://twi")]
    );
    assert_eq!(
        split_links("tch.tv/clip"),
        vec![LinkRun::Text("tch.tv/clip")]
    );
}
