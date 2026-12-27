//! Finds the tags of an HTML file, as far as the check needs them.

/// One that opens an element.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct Tag {
	/// In lowercase.
	pub name: String ,
	pub attributes: Vec<Attribute> ,
	/// Where it starts in the file.
	pub at: usize ,
	/// Where what is in it starts.
	pub end: usize ,
	/// Whether there is something in a script or a style. Others have nothing here.
	pub has_content: bool ,
}

#[ derive( Debug , PartialEq , Eq ) ]
pub struct Attribute {
	/// In lowercase.
	pub name: String ,
	pub value: String ,
	pub at: usize ,
	/// Right after its value.
	pub end: usize ,
}

impl Tag {
	pub fn get( &self , name: &str ) -> Option<&Attribute> {
		self.attributes.iter().find( |one| one.name == name )
	}
}

pub fn tags( text: &str ) -> Vec<Tag> {
	let mut tags = Vec::new();
	let mut at = 0;
	while let Some( found ) = text[ at.. ].find( '<' ) {
		let start = at + found;
		let rest = &text[ start + 1.. ];
		if rest.starts_with( "!--" ) {
			at = rest.find( "-->" ).map_or( text.len() , |end| start + 1 + end + 3 );
			continue;
		}
		at = start + 1;
		if !rest.starts_with( |sign: char| sign.is_ascii_alphabetic() ) {
			continue;
		}
		let ends = |sign: char| sign.is_ascii_whitespace() || sign == '>' || sign == '/';
		let name = &rest[ ..rest.find( ends ).unwrap_or( rest.len() ) ];
		at += name.len();
		let mut tag = Tag {
			name: name.to_ascii_lowercase() ,
			attributes: Vec::new() ,
			at: start ,
			end: 0 ,
			has_content: false ,
		};
		at = attributes( text , at , &mut tag.attributes );
		tag.end = at;
		if matches!( &*tag.name , "script" | "style" | "textarea" | "title" ) {
			// Only its own end counts in it.
			let rest = &text[ at.. ];
			let is_end = |( place , _ ): &( usize , &str )| {
				let name = rest.as_bytes().get( place + 2..place + 2 + tag.name.len() );
				name.is_some_and( |name| name.eq_ignore_ascii_case( tag.name.as_bytes() ) )
			};
			let end = rest.match_indices( "</" ).find( is_end ).map_or( rest.len() , |( end , _ )| end );
			tag.has_content = !rest[ ..end ].trim().is_empty();
			at += end;
		}
		tags.push( tag );
	}
	tags
}

/// Reads them up to the end of the tag, and gives where that is.
fn attributes( text: &str , mut at: usize , found: &mut Vec<Attribute> ) -> usize {
	loop {
		let rest = &text[ at.. ];
		let gap = |sign: char| sign.is_ascii_whitespace() || sign == '/';
		at += rest.len() - rest.trim_start_matches( gap ).len();
		let rest = &text[ at.. ];
		if rest.is_empty() {
			return at;
		}
		if rest.starts_with( '>' ) {
			return at + 1;
		}
		let start = at;
		// A = at the start belongs to the name.
		let ends = |( place , sign ): &( usize , char )| {
			gap( *sign ) || *sign == '>' || ( *sign == '=' && *place > 0 )
		};
		let length = rest.char_indices().find( ends ).map_or( rest.len() , |( place , _ )| place );
		let name = rest[ ..length ].to_ascii_lowercase();
		at += length;
		let mut value = String::new();
		if let Some( rest ) = text[ at.. ].trim_ascii_start().strip_prefix( '=' ) {
			let rest = rest.trim_ascii_start();
			at = text.len() - rest.len();
			let quote = rest.chars().next().filter( |sign| [ '"' , '\'' ].contains( sign ) );
			let raw = if let Some( quote ) = quote {
				let end = rest[ 1.. ].find( quote );
				at += end.map_or( rest.len() , |end| end + 2 );
				&rest[ 1..end.map_or( rest.len() , |end| end + 1 ) ]
			} else {
				let end = rest.find( |sign: char| sign.is_ascii_whitespace() || sign == '>' );
				at += end.unwrap_or( rest.len() );
				&rest[ ..end.unwrap_or( rest.len() ) ]
			};
			value = raw.replace( "&amp;" , "&" );
		}
		found.push( Attribute { name , value , at: start , end: at } );
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn what_is_found() {
		let text =
			"<!doctype html><!-- <b> --><A Href='x>y' b=c d>1 < 2</a>\n<img src=a.png/><br/>";
		let tags = tags( text );
		let names: Vec<_> = tags.iter().map( |tag| tag.name.as_str() ).collect();
		assert_eq!( names , [ "a" , "img" , "br" ] );
		let shown: Vec<_> =
			tags[ 0 ].attributes.iter().map( |one| ( &*one.name , &*one.value ) ).collect();
		assert_eq!( shown , [ ( "href" , "x>y" ) , ( "b" , "c" ) , ( "d" , "" ) ] );
		assert_eq!( &text[ tags[ 0 ].attributes[ 1 ].at.. ][ ..3 ] , "b=c" );
	}

	#[ test ]
	fn the_content_of_a_script() {
		let found = tags( "<script>if ( a < b ) '<p>'</SCRIPT><script src=a>\n</script><p>" );
		let shown: Vec<_> = found.iter().map( |tag| ( &*tag.name , tag.has_content ) ).collect();
		assert_eq!( shown , [ ( "script" , true ) , ( "script" , false ) , ( "p" , false ) ] );
	}

	#[ test ]
	fn many_tags_take_no_longer_than_their_text() {
		let start = std::time::Instant::now();
		assert_eq!( tags( &"<title></TITLE>".repeat( 200_000 ) ).len() , 200_000 );
		assert!( start.elapsed() < std::time::Duration::from_secs( 20 ) );
	}

	#[ test ]
	fn what_never_ends() {
		for text in [
			"<" ,
			"<a" ,
			"<a b" ,
			"<a b=" ,
			"<a b='c" ,
			"<a b=\"" ,
			"<!--" ,
			"<script>a" ,
			"<a =" ,
			"<\u{e9}" ,
			"<a \u{e9}='\u{e9}" ,
		] {
			tags( text );
		}
	}
}
