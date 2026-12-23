//! Folded text and its words, which searching and comparing go by.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

/// Scripts that are written without spaces. Each letter of theirs is a word.
const ALONE: &str = r"\p{Han}\p{Hiragana}\p{Katakana}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}";

static WORD: LazyLock<Regex> = LazyLock::new( || {
	let pattern = format!( r"[{ALONE}&&[\p{{L}}\p{{N}}]]|[\p{{L}}\p{{N}}--[{ALONE}]]+" );
	Regex::new( &pattern ).expect( "the pattern is good" )
} );

/// Writes a text so that case, accents and other forms of the same letter make no
/// difference.
pub( super ) fn fold( text: &str ) -> String {
	if text.is_ascii() {
		return text.to_ascii_lowercase();
	}
	let lower = text.nfkd().collect::<String>().to_lowercase();
	lower.nfkd().filter( |&letter| !is_combining_mark( letter ) ).collect()
}

/// How long a text can be once it is folded, in bytes. One letter can become 18.
pub( super ) fn folded_most( text: &str ) -> usize {
	text.len() * if text.is_ascii() { 1 } else { 12 }
}

/// Gives the words of a text, folded, each once.
pub( crate ) fn words( text: &str ) -> Vec<String> {
	let folded = fold( text );
	let mut words: Vec<_> = WORD.find_iter( &folded ).map( |word| word.as_str().to_owned() ).collect();
	words.sort_unstable();
	words.dedup();
	words
}
