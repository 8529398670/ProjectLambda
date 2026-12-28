//! What a file, a part and a redirect of a public site can be called, and the type of each file.

/// The longest path of a file.
const LONGEST: usize = 300;

/// Where live addresses of a site begin.
const LIVE: &str = "_live/";

/// What is wrong with the path of a file, if anything.
pub fn check_path( path: &str ) -> Result<() , &'static str> {
	if path.is_empty() || path.len() > LONGEST {
		return Err( "must have 1 to 300 characters" );
	}
	if !path.bytes().all( |byte| byte.is_ascii_alphanumeric() || b"-_./".contains( &byte ) ) {
		return Err( "can have only letters, digits and - _ . /" );
	}
	if path.split( '/' ).any( |part| part.is_empty() || part.starts_with( '.' ) ) {
		return Err( "must not begin or end with /, and no part of it begins with a dot" );
	}
	if path.starts_with( LIVE ) || path == LIVE.trim_end_matches( '/' ) {
		return Err( "must not be below _live, which is for something else" );
	}
	Ok( () )
}

pub fn is_part( name: &str ) -> bool {
	!name.is_empty()
		&& name.len() <= 80
		&& name.bytes().all( |byte| {
			byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains( &byte )
		})
}

/// Whether a redirect can lead there: to a path of the site, or to another site.
pub fn is_target( to: &str ) -> bool {
	let good = |byte: u8| byte.is_ascii_graphic() && !b"\"<>\\^`{|}".contains( &byte );
	let is_own = to.starts_with( '/' ) && !to.starts_with( "//" );
	to.len() <= 2000
		&& to.bytes().all( good )
		&& ( is_own
			|| to.strip_prefix( "https://" )
				.is_some_and( |rest| !rest.starts_with( '/' ) && !rest.is_empty() ) )
}

/// What a browser is told that a file is. One that is on no list is only for downloading.
pub fn kind_of( path: &str ) -> Option<&'static str> {
	let ending = path.rsplit_once( '.' ).map_or( "" , |( _ , ending )| ending ).to_ascii_lowercase();
	Some( match ending.as_str() {
		"html" => "text/html; charset=utf-8" ,
		"js" | "mjs" => "text/javascript; charset=utf-8" ,
		"css" => "text/css; charset=utf-8" ,
		"txt" | "md" => "text/plain; charset=utf-8" ,
		"json" | "map" => "application/json" ,
		"webmanifest" => "application/manifest+json" ,
		"xml" => "application/xml; charset=utf-8" ,
		"rss" => "application/rss+xml; charset=utf-8" ,
		"atom" => "application/atom+xml; charset=utf-8" ,
		"ics" => "text/calendar; charset=utf-8" ,
		"vtt" => "text/vtt; charset=utf-8" ,
		"svg" => "image/svg+xml" ,
		"png" => "image/png" ,
		"jpg" | "jpeg" => "image/jpeg" ,
		"gif" => "image/gif" ,
		"webp" => "image/webp" ,
		"avif" => "image/avif" ,
		"ico" => "image/x-icon" ,
		"woff" => "font/woff" ,
		"woff2" => "font/woff2" ,
		"ttf" => "font/ttf" ,
		"mp3" => "audio/mpeg" ,
		"m4a" => "audio/mp4" ,
		"ogg" => "audio/ogg" ,
		"wav" => "audio/wav" ,
		"mp4" => "video/mp4" ,
		"webm" => "video/webm" ,
		"wasm" => "application/wasm" ,
		"pdf" => "application/pdf" ,
		_ => return None ,
	})
}

/// Whether gzip makes a file of this kind much smaller.
pub fn is_text( kind: &str ) -> bool {
	kind.starts_with( "text/" )
		|| kind.starts_with( "application/" ) && kind != "application/pdf"
		|| matches!( kind , "image/svg+xml" | "font/ttf" )
}

/// Finds each `<!--part:name-->` of a page: from where to where it is, and the name.
pub fn marks( page: &[ u8 ] ) -> Vec<( u64 , u64 , String )> {
	const START: &[ u8 ] = b"<!--part:";
	const END: &[ u8 ] = b"-->";
	let ( mut found , mut at ) = ( Vec::new() , 0 );
	while let Some( next ) = page[ at.. ].windows( START.len() ).position( |some| some == START ) {
		let ( from , inside ) = ( at + next , at + next + START.len() );
		at = inside;
		let length = page[ inside.. ].iter().take( 81 ).position( |byte| *byte == END[ 0 ] );
		// A name can have a dash too, so the end is where all three signs are.
		let end = page[ inside.. ].windows( END.len() ).take( 81 ).position( |some| some == END );
		let ( Some( _ ) , Some( end ) ) = ( length , end ) else { continue };
		let name = String::from_utf8_lossy( &page[ inside..inside + end ] );
		if is_part( &name ) {
			at = inside + end + END.len();
			found.push( ( from as u64 , at as u64 , name.into_owned() ) );
		}
	}
	found
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn paths() {
		for good in [ "index.html" , "a/b-c_d.E.png" , "404.html" , "_lively" , "a/_live/b" ] {
			assert_eq!( check_path( good ) , Ok( () ) , "{good}" );
		}
		for bad in [
			"" ,
			"/a" ,
			"a/" ,
			"a//b" ,
			".." ,
			"../a" ,
			"a/../b" ,
			"a/./b" ,
			".well-known/a" ,
			"a/.b" ,
			"a b" ,
			"a%2e" ,
			"a\\b" ,
			"ä" ,
			"a\0" ,
			"_live" ,
			"_live/a" ,
			&"a".repeat( 301 ) ,
		] {
			assert!( check_path( bad ).is_err() , "{bad}" );
		}
	}

	#[ test ]
	fn targets() {
		for good in [ "/" , "/a?b=c#d" , "https://a.example/b" ] {
			assert!( is_target( good ) , "{good}" );
		}
		for bad in [
			"" ,
			"a" ,
			"//a.example" ,
			"http://a.example" ,
			"javascript:alert(1)" ,
			"https://" ,
			"https:///a" ,
			"/a\r\nb: c" ,
			"/a b" ,
			"/\\a.example" ,
		] {
			assert!( !is_target( bad ) , "{bad}" );
		}
	}

	#[ test ]
	fn where_the_parts_go() {
		let page = b"<!--part:menu-->a<!--part:big-foot--><!--part:No--><!--part:--><!--part:x";
		let want = [ ( 0 , 16 , "menu" ) , ( 17 , 37 , "big-foot" ) ];
		let want = want.map( |( from , to , name )| ( from , to , name.to_owned() ) );
		assert_eq!( marks( page ) , want );
		assert_eq!( &page[ 17..37 ] , b"<!--part:big-foot-->" );
	}
}
