//! Texts that fuzzing found to crash or hang. Each stays here for good.

use raptor_sql::{Language, mysql::MySql};

const FINDS: &[&str] = &[
    // The lexer stood still at a delimiter inside an executable comment.
    "DELIMITER $u/\n/*!5/*!580;00x  $u/ a",
    "DELIMITER $$\n/*!80000 $$ */ SELECT 1$$",
];

#[test]
fn every_find_ends_with_tokens_that_cover_the_text() {
    for text in FINDS {
        let tokens = MySql::default().tokens(text);
        assert_eq!(tokens.iter().map(|t| t.span.len()).sum::<usize>(), text.len(), "{text}");
        MySql::default().split(text);
        MySql::default().inspect(text);
    }
}
