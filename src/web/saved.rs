//! What a browser keeps of a page to open it without the host: one HTML text with every file in
//! it. A locked frame gets nothing from a service worker, so there is nowhere else for them.

use std::collections::{ BTreeMap , BTreeSet };
use std::fmt::Write as _;
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use regex::{ Captures , Regex };

use super::files::decode;
use super::headers::LIBRARY_PREFIX;
use crate::check::{ Script , Tag , tags };
use crate::encryption::script_hash;
use crate::json::Json;

/// The longest text that is made for a page. Of a larger one nothing is kept.
const MOST: usize = 32 * 1024 * 1024;

/// What a script of a page is called for the others. Only the import map knows such a name.
const NAME: &str = "saved:/";
/// Stands for a file of the library, which the shell puts in when it opens the page, so that both
/// are of one version.
const LIBRARY: &str = "saved:lib/";

/// The name of a script in an import. The names in comments and texts look the same, so the word
/// before it is looked at too.
static IMPORTS: LazyLock<Regex> =
	LazyLock::new( || regex( r#"\b(?:from\s*|import\s*\(?\s*)(?:"([^"\n]*)"|'([^'\n]*)')"# ) );
/// An address in a stylesheet.
static ADDRESSES: LazyLock<Regex> = LazyLock::new( || {
	regex(
		r#"(?i)url\(\s*(?:"([^"\n]*)"|'([^'\n]*)'|([^"'()\s]+))\s*\)|@import\s+(?:"([^"\n]*)"|'([^'\n]*)')"# ,
	)
});

fn regex( pattern: &str ) -> Regex {
	Regex::new( pattern ).expect( "the pattern is right" )
}

/// The kind and the contents of a file.
pub( super ) type Found<'a> = Option<( &'a str , &'a [ u8 ] )>;

/// Finds files by their paths, each from the folder that all of them are in.
pub( super ) struct Files<'a , Find: Fn( &str ) -> Found<'a>>( pub Find );

/// Where an address in a file leads.
enum Place {
	Own( String ) ,
	Library( String ) ,
	/// Another site, or something that is no file.
	Other ,
}

/// A script with other names in its imports.
struct Module {
	text: String ,
	imports: BTreeSet<String> ,
}

impl<'a , Find: Fn( &str ) -> Found<'a>> Files<'a , Find> {
	/// Makes the text of a page and the hash of its import map. There is nothing for one that is
	/// too large. `wasm` is whether it can run WebAssembly.
	pub fn page( &self , wasm: bool ) -> Option<Json> {
		let page = str::from_utf8( ( self.0 )( "index.html" )?.1 ).ok()?;
		let tags = tags( page );
		let mut scripts = BTreeMap::new();
		let mut html = String::with_capacity( page.len() );
		let ( mut done , mut first ) = ( 0 , None );
		for tag in &tags {
			if tag.name == "script" && first.is_none() {
				html.push_str( &page[ done..tag.at ] );
				( done , first ) = ( tag.at , Some( html.len() ) );
			}
			for attribute in &tag.attributes {
				let Some( value ) =
					self.attribute( tag , &attribute.name , &attribute.value , &mut scripts )
				else {
					continue;
				};
				html.push_str( &page[ done..attribute.at ] );
				write!( html , "{}=\"{value}\"" , attribute.name ).expect( "a String takes it" );
				done = attribute.end;
				if html.len() > MOST {
					return None;
				}
			}
		}
		html.push_str( &page[ done.. ] );

		let map = self.map( scripts )?;
		let mut hash = String::new();
		if let ( Some( map ) , Some( first ) ) = ( map , first ) {
			hash = script_hash( &map );
			html.insert_str( first , &format!( "<script type=\"importmap\">{map}</script>" ) );
		}
		( html.len() <= MOST ).then( || {
			Json::object( [ ( "html" , html.into() ) , ( "map" , hash.into() ) , ( "wasm" , wasm.into() ) ] )
		})
	}

	/// The import map with every script that another one names.
	#[ expect( clippy::option_option , reason = "too large is something else than none" ) ]
	fn map( &self , entries: BTreeMap<String , Module> ) -> Option<Option<String>> {
		let mut wanted: Vec<String> =
			entries.into_values().flat_map( |module| module.imports ).collect();
		let mut imports = BTreeMap::new();
		let mut size = 0;
		while let Some( name ) = wanted.pop() {
			if imports.contains_key( &name ) {
				continue;
			}
			let Some( ( kind , body ) ) = ( self.0 )( &name ) else { continue };
			let address = if is_script( kind ) {
				let module = self.script( &name , body );
				let address = data( kind , module.text.as_bytes() );
				wanted.extend( module.imports );
				address
			} else {
				data( kind , body )
			};
			size += address.len();
			if size > MOST {
				return None;
			}
			imports.insert( name , address );
		}
		if imports.is_empty() {
			return Some( None );
		}
		let imports =
			imports.into_iter().map( |( name , address )| ( name_of( &name ) , Json::from( address ) ) );
		Some( Some( Json::object( [ ( "imports" , Json::Object( imports.collect() ) ) ] ).to_string() ) )
	}

	/// What an attribute has in the saved text, if that is something else.
	fn attribute(
		&self ,
		tag: &Tag ,
		name: &str ,
		value: &str ,
		scripts: &mut BTreeMap<String , Module> ,
	) -> Option<String> {
		match ( &*tag.name , name ) {
			( "script" , "src" ) => {
				if let Place::Own( path ) = place( "" , value )
					&& let Some( ( kind , body ) ) = ( self.0 )( &path )
				{
					let module = self.script( &path , body );
					let address = data( kind , module.text.as_bytes() );
					scripts.insert( path , module );
					return Some( address );
				}
				self.address( "" , value , 0 )
			}
			( "link" , "href" ) => {
				let is_early = tag.get( "rel" ).is_some_and( |rel| {
					let rel = rel.value.to_ascii_lowercase();
					rel.contains( "preload" ) || rel.contains( "prefetch" )
				});
				// All of it is there already.
				if is_early { Some( String::new() ) } else { self.address( "" , value , 0 ) }
			}
			( "img" | "source" | "video" | "audio" | "track" | "input" , "src" )
			| ( "video" , "poster" )
			| ( "image" , "href" | "xlink:href" ) => self.address( "" , value , 0 ) ,
			( "img" | "source" , "srcset" ) => {
				let parts = pictures( value ).into_iter().map( |( address , size )| {
					let address =
						self.address( "" , address , 0 ).unwrap_or_else( || address.to_owned() );
					format!( "{address} {size}" ).trim_end().to_owned()
				});
				Some( parts.collect::<Vec<_>>().join( ", " ).replace( '"' , "&quot;" ) )
			}
			_ => None ,
		}
	}

	/// A file as an address that has all of it, if there is one at an address.
	fn address( &self , folder: &str , address: &str , depth: usize ) -> Option<String> {
		match place( folder , address ) {
			Place::Own( path ) => {
				let ( kind , body ) = ( self.0 )( &path )?;
				let mut made = if kind.starts_with( "text/css" ) {
					data( kind , self.styles( &path , body , depth ).as_bytes() )
				} else {
					data( kind , body )
				};
				// It names a part of the file.
				if let Some( ( _ , part ) ) = address.trim().split_once( '#' ) {
					made.push( '#' );
					made.push_str( &part.replace( '"' , "%22" ) );
				}
				Some( made )
			}
			Place::Library( path ) => Some( format!( "{LIBRARY}{path}" ) ) ,
			Place::Other => None ,
		}
	}

	/// A stylesheet with everything that it loads in it.
	pub fn styles( &self , path: &str , body: &[ u8 ] , depth: usize ) -> String {
		/// Two that import each other would go on for ever.
		const DEEPEST: usize = 8;
		let styles = String::from_utf8_lossy( body );
		if depth > DEEPEST {
			return String::new();
		}
		let folder = folder_of( path );
		ADDRESSES
			.replace_all( &styles , |found: &Captures<'_>| {
				let address = group( found ).0;
				// One of the library cannot be put into a text that has no place for it.
				let own = match place( folder , address ) {
					Place::Own( _ ) => self.address( folder , address , depth + 1 ) ,
					_ => None ,
				};
				let is_import = found[ 0 ].starts_with( '@' );
				own.map_or_else(
					|| found[ 0 ].to_owned() ,
					|own| format!( "{}url(\"{own}\")" , if is_import { "@import " } else { "" } ) ,
				)
			})
			.into_owned()
	}

	/// A script whose imports have the names of the import map.
	fn script( &self , path: &str , body: &[ u8 ] ) -> Module {
		let script = String::from_utf8_lossy( body );
		let read = Script::read( &script );
		let folder = folder_of( path );
		let ( mut text , mut done , mut imports ) = ( String::new() , 0 , BTreeSet::new() );
		for found in IMPORTS.captures_iter( &read.text ) {
			let start = found.get( 0 ).expect( "it is the whole" ).start();
			let ( name , at ) = group( &found );
			// In a text there is no code at that place.
			let is_code = read.code[ start.. ].starts_with( [ 'f' , 'i' ] );
			let is_address = [ "./" , "../" , "/" ].iter().any( |one| name.starts_with( one ) );
			let Place::Own( path ) = place( folder , name ) else { continue };
			if !is_code || !is_address || ( self.0 )( &path ).is_none() {
				continue;
			}
			text.push_str( &script[ done..at.start ] );
			text.push_str( &name_of( &path ) );
			done = at.end;
			imports.insert( path );
		}
		text.push_str( &script[ done.. ] );
		// Two with the same text would be one module, because the text is their address.
		write!( text , "\n// {}" , name_of( path ) ).expect( "a String takes it" );
		Module { text , imports }
	}
}

/// The group that a pattern with several found, and where.
fn group<'a>( found: &Captures<'a> ) -> ( &'a str , std::ops::Range<usize> ) {
	let group = found.iter().skip( 1 ).flatten().next().expect( "one of them is there" );
	( group.as_str() , group.range() )
}

/// The addresses in a `srcset`, each with its size. An address can have commas in it, but not at
/// its end.
fn pictures( value: &str ) -> Vec<( &str , &str )> {
	let mut found = Vec::new();
	let mut rest = value;
	loop {
		rest = rest.trim_start_matches( |one: char| one == ',' || one.is_whitespace() );
		if rest.is_empty() {
			return found;
		}
		let ( address , after ) =
			rest.split_at( rest.find( char::is_whitespace ).unwrap_or( rest.len() ) );
		let whole = address.trim_end_matches( ',' );
		let ( size , next ) = if whole.len() < address.len() {
			( "" , after )
		} else {
			after.split_once( ',' ).unwrap_or( ( after , "" ) )
		};
		found.push( ( whole , size.trim() ) );
		rest = next;
	}
}

fn is_script( kind: &str ) -> bool {
	kind.starts_with( "text/javascript" )
}

fn folder_of( path: &str ) -> &str {
	path.rsplit_once( '/' ).map_or( "" , |( folder , _ )| folder )
}

/// The name of a script, written as a browser writes it.
fn name_of( path: &str ) -> String {
	let mut name = NAME.to_owned();
	for byte in path.bytes() {
		if byte.is_ascii_alphanumeric() || b"-._~/".contains( &byte ) {
			name.push( char::from( byte ) );
		} else {
			write!( name , "%{byte:02X}" ).expect( "a String takes it" );
		}
	}
	name
}

fn place( folder: &str , address: &str ) -> Place {
	let address = address.trim().split( [ '#' , '?' ] ).next().unwrap_or_default();
	if let Some( path ) = address.strip_prefix( LIBRARY_PREFIX ) {
		let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._/".contains( &byte );
		return if path.bytes().all( is_plain ) {
			Place::Library( path.to_owned() )
		} else {
			Place::Other
		};
	}
	// A : before the first / ends the name of a scheme.
	let is_far = address.split( '/' ).next().is_some_and( |start| start.contains( ':' ) );
	if address.is_empty() || address.starts_with( '/' ) || is_far {
		return Place::Other;
	}
	let Some( address ) = decode( address ) else { return Place::Other };
	let mut parts: Vec<&str> = folder.split( '/' ).filter( |part| !part.is_empty() ).collect();
	for part in address.split( '/' ) {
		match part {
			"" | "." => {}
			".." => drop( parts.pop() ) ,
			_ => parts.push( part ) ,
		}
	}
	Place::Own( parts.join( "/" ) )
}

/// An address that is the file itself.
pub( super ) fn data( kind: &str , body: &[ u8 ] ) -> String {
	let mut address = format!( "data:{};base64," , kind.replace( ' ' , "" ) );
	STANDARD.encode_string( body , &mut address );
	address
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	const JS: &str = "text/javascript; charset=utf-8";
	const CSS: &str = "text/css; charset=utf-8";

	fn saved( files: &[ ( &str , &str , &str ) ] ) -> ( String , String ) {
		let find = |name: &str| {
			let found = files.iter().find( |( one , _ , _ )| *one == name );
			found.map( |( _ , kind , body )| ( *kind , body.as_bytes() ) )
		};
		let made = Files( find ).page( false ).unwrap();
		let Json::Object( made ) = made else { panic!( "no object" ) };
		let text = |name| match made.get( name ) {
			Some( Json::Text( text ) ) => text.clone() ,
			_ => panic!( "no {name}" ) ,
		};
		( text( "html" ) , text( "map" ) )
	}

	#[ test ]
	fn every_file_is_in_the_text() {
		let page = "<!doctype html><link rel=stylesheet href='css/a.css?1'><link rel=modulepreload href=app.js>\
			<link rel=\"stylesheet\" href=\"/_host/lib/host.css\"><img src=pic%20one.png srcset=\"b.png 2x, no.png 3x\">\
			<script src=\"/_host/lib/host.js\"></script><script type=module src=./app.js defer></script><a href=app.js>x</a>";
		let app = "import { b } from './js/b.js'; import( \"./js/c d.js\" ); // import './no.js'\nlet a = \"import './js/b.js'\";";
		let ( html , map ) = saved( &[
			( "index.html" , "text/html" , page ) ,
			( "app.js" , JS , app ) ,
			( "js/b.js" , JS , "import '../js/c d.js';import x from 'bare';" ) ,
			( "js/c d.js" , JS , "import './b.js'" ) ,
			( "css/a.css" , CSS , "@import 'b.css'; a { b: url( ../b.png ) url('https://a.b/c') }" ) ,
			( "css/b.css" , CSS , "@import url(a.css);" ) ,
			( "b.png" , "image/png" , "B" ) ,
			( "pic one.png" , "image/png" , "P" ) ,
		]);
		for part in [
			"src=\"data:image/png;base64,UA==\"" ,
			"srcset=\"data:image/png;base64,Qg== 2x, no.png 3x\"" ,
			"href=\"saved:lib/host.css\"" ,
			"src=\"saved:lib/host.js\"" ,
			"<link rel=modulepreload href=\"\">" ,
			"<a href=app.js>" ,
		] {
			assert!( html.contains( part ) , "{part} in {html}" );
		}
		let ( _ , rest ) = html.split_once( "<script type=\"importmap\">" ).unwrap();
		let ( text , rest ) = rest.split_once( "</script>" ).unwrap();
		assert!( rest.starts_with( "<script src=\"saved:lib/host.js\"" ) );
		assert_eq!( script_hash( text ) , map );
		assert!( map.starts_with( "sha256-" ) && map.len() == 51 , "{map}" );
		assert!( text.contains( "saved:/js/b.js" ) && text.contains( "saved:/js/c%20d.js" ) );
		assert!( !text.contains( "saved:/app.js" ) );
		let new = app.replacen( "./js/b.js" , "saved:/js/b.js" , 1 ).replacen(
			"./js/c d.js" ,
			"saved:/js/c%20d.js" ,
			1 ,
		) + "\n// saved:/app.js";
		assert!( html.contains( &data( JS , new.as_bytes() ) ) );
	}

	#[ test ]
	fn parts_of_files_and_addresses_with_commas() {
		let page = "<img src='a.svg#icon'><img srcset='data:image/png;base64,AA== 2x, a.svg, a.svg 3x'>";
		let ( html , _ ) =
			saved( &[ ( "index.html" , "text/html" , page ) , ( "a.svg" , "image/svg+xml" , "S" ) ] );
		let svg = data( "image/svg+xml" , b"S" );
		let all = format!( "data:image/png;base64,AA== 2x, {svg}, {svg} 3x" );
		assert_eq!( html , format!( "<img src=\"{svg}#icon\"><img srcset=\"{all}\">" ) );
	}

	#[ test ]
	fn a_page_without_modules() {
		let ( html , map ) = saved( &[
			(
				"index.html" ,
				"text/html" ,
				"<script src=a.js></script><p>é</p><img src=\"../../a.js\">" ,
			) ,
			( "a.js" , JS , "1" ) ,
		]);
		let script = data( JS , b"1\n// saved:/a.js" );
		let address = data( JS , b"1" );
		assert_eq!(
			html ,
			format!( "<script src=\"{script}\"></script><p>é</p><img src=\"{address}\">" )
		);
		assert_eq!( map , "" );
	}
}
