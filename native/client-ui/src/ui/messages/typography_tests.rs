use super::*;

#[test]
fn markdown_blocks_share_space_and_keep_headings_with_their_text() {
    let paragraph = Block::Paragraph(Vec::new());
    let heading = Block::Heading(2, Vec::new());
    let gap = md_gap(&paragraph, &paragraph, false);
    assert_eq!(gap, md_margins(&paragraph, false).1);
    assert!(md_gap(&paragraph, &heading, false) > md_gap(&heading, &paragraph, false));
    assert!(md_gap(&paragraph, &paragraph, true) < gap);
}

#[test]
fn heading_sizes_descend_to_the_body_size() {
    let theme = ThemeTokens::builtin("default", false);
    for level in 1..4 {
        assert!(heading_size(level, &theme) > heading_size(level + 1, &theme));
    }
    assert_eq!(heading_size(4, &theme), prose_size(&theme));
    assert!(reply_line_height(&theme) > prose_size(&theme));
}
