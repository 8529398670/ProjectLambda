use std::collections::{ BTreeMap , HashMap , HashSet };
use std::io::Write as _;
use std::sync::{ Arc , LazyLock , Mutex , MutexGuard , OnceLock , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use hyper::header::{
	ACCEPT_ENCODING , CONTENT_ENCODING , CONTENT_TYPE , ETAG , HeaderName , HeaderValue , IF_NONE_MATCH ,
	REFRESH , VARY ,
};
use hyper::{ HeaderMap , StatusCode };
use regex::Regex;

use super::Response;
use super::headers::{
	Allowed , HOST_PREFIX , LIBRARY_PREFIX , SHELL_PAGES , SHELL_PREFIX , WORKER_PATH , shell_policy ,
};
use super::saved;
use crate::encryption::{ Uuid , file_tag };
use crate::json::{ Json , Object };
use crate::language;
use crate::pieces::Piece;

/// The files that come with the host: `shell/`, `lib/` and `config/language.yaml`.
/// `build.rs` puts them here.
pub const OWN_FILES: &[ ( &str , &[ u8 ] ) ] = include!( concat!( env!( "OUT_DIR" ) , "/own_files.rs" ) );

/// The host's own stylesheet, which every page can load.
const STYLES: &str = "lib/host.css";
/// The library for pages, and what it has in place of a line that names it.
const SCRIPT: &str = "lib/host.js";
const STROKES: &[ ( &str , &str ) ] = &[ ( "	/* strokes.js */\n" , "lib/strokes.js" ) ];

/// The library for scripts, and the same for that.
const FOR_SCRIPTS: &str = "lib/script.js";
const ITS_PARTS: &[ ( &str , &str ) ] = &[
	( "/* sodium.js */\n" , "shell/vendor/sodium.js" ) ,
	( "/* known_answers.js */\n" , "shell/js/known_answers.js" ) ,
	( "/* crypto.js */\n" , "shell/js/crypto.js" ) ,
];

/// The script that opens the shell without the host, and the lines in it that the host writes.
const WORKER: &str = "shell/worker.js";
const WORKER_LINES: [ &str; 2 ] = [ "const VERSION = \"\";\n" , "const PAGES = [];\n" ];

/// How the addresses of the reader for codes begin. The shell loads it only when it needs it.
const CODE_READER: &str = "/_host/shell/vendor/zxing_reader.";

/// Says which version of the shell an answer is from.
const VERSION: HeaderName = HeaderName::from_static( "lambda-version" );

/// The address of a file in the shell's page.
static OWN_ADDRESS: LazyLock<Regex> = LazyLock::new( || {
	Regex::new( r#"(src|href)="(/_host/(?:shell|lib)/[^"?]+)""# ).expect( "the pattern is right" )
});

/// How long the files of an old version of a page stay in memory after they were asked for.
const OLD_LASTS: Duration = Duration::from_secs( 60 * 60 );

/// Those files and the ones of every page, ready to send.
#[ derive( Debug ) ]
pub struct Files {
	/// Stands for all of the host's own files. A shell is made of files of one version only.
	version: HeaderValue ,
	shell_page: File ,
	/// What is there in its place while the host is updated.
	closed_page: Bytes ,
	/// The rest of the host's own, by address.
	others: HashMap<String , File> ,
	/// By the version of the page, with when it was used last.
	pages: Mutex<HashMap<Uuid , ( Arc<Page> , Instant )>> ,
}

/// The files of one version of a page.
#[ derive( Debug ) ]
pub struct Page {
	/// By their paths in its folder.
	files: HashMap<String , File> ,
	/// All of it in one file, once a browser asked for that. There is none if that is too large.
	saved: OnceLock<Option<File>> ,
	allowed: Allowed ,
}

#[ derive( Debug ) ]
struct File {
	kind: &'static str ,
	/// A weak tag, because the compressed file has it too.
	tag: HeaderValue ,
	body: Bytes ,
	/// The same compressed, unless that is no smaller.
	packed: Option<Bytes> ,
}

impl Files {
	/// Reads and compresses everything once.
	///
	/// # Errors
	///
	/// If the shell's page is missing or its texts cannot be read.
	pub fn read( source: &[ ( &str , &[ u8 ] ) ] ) -> Result<Self> {
		let ( mut shell_page , mut worker , mut closed_page ) = ( None , None , Bytes::new() );
		let mut others = HashMap::new();
		for &( name , body ) in source {
			if name == "shell/index.html" {
				shell_page = Some( str::from_utf8( body )? );
			} else if name == WORKER {
				worker = Some( str::from_utf8( body )? );
			} else if name == "config/language.yaml" {
				let texts = language::read( str::from_utf8( body )? ).context( name.to_owned() )?;
				closed_page = write_closed( &texts );
				let name = "language.json";
				let file = File::new( name , Json::Object( texts ).to_string().into() )?;
				others.insert( format!( "{SHELL_PREFIX}{name}" ) , file );
			} else if name == STYLES {
				let whole = join_styles( source , str::from_utf8( body )? )?;
				others.insert( format!( "{HOST_PREFIX}{name}" ) , File::new( name , whole.into() )? );
			} else if let Some( parts ) = match name {
				SCRIPT => Some( STROKES ) ,
				FOR_SCRIPTS => Some( ITS_PARTS ) ,
				_ => None ,
			} {
				let whole = with_parts( source , str::from_utf8( body )? , parts )?;
				others.insert( format!( "{HOST_PREFIX}{name}" ) , File::new( name , whole.into() )? );
			} else {
				others.insert( format!( "{HOST_PREFIX}{name}" ) , File::new( name , copy( body ) )? );
			}
		}
		let shell_page = shell_page.context( "shell/index.html is missing" )?;
		let worker = worker.with_context( || format!( "{WORKER} is missing" ) )?;
		let name = "library.json";
		let library = File::new( name , library_of( &others ).to_string().into() )?;
		others.insert( format!( "{SHELL_PREFIX}{name}" ) , library );

		let version = version_of( shell_page , worker , &others );
		let stamped = format!( "$1=\"$2?v={version}\"" );
		let shell_page = OWN_ADDRESS.replace_all( shell_page , stamped ).into_owned();
		let shell_page = File::new( "index.html" , shell_page.into() )?;
		let name = "kept.json";
		let kept = File::new( name , kept_of( &others , &version ).to_string().into() )?;
		others.insert( format!( "{SHELL_PREFIX}{name}" ) , kept );
		let [ own_version , own_pages ] = WORKER_LINES;
		let pages = Json::List( SHELL_PAGES.map( Json::from ).into() );
		let worker = worker
			.replace( own_version , &format!( "const VERSION = \"{version}\";\n" ) )
			.replace( own_pages , &format!( "const PAGES = {pages};\n" ) );
		others.insert( WORKER_PATH.to_owned() , File::new( WORKER , worker.into() )? );
		let version = HeaderValue::from_str( &version )?;
		Ok( Self { version , shell_page , closed_page , others , pages: Mutex::default() } )
	}

	fn pages( &self ) -> MutexGuard<'_ , HashMap<Uuid , ( Arc<Page> , Instant )>> {
		// A panic cannot leave the list half changed.
		self.pages.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Prepares the files of a page.
	///
	/// # Errors
	///
	/// If one cannot be compressed.
	pub fn add( &self , page: &Piece ) -> Result<Arc<Page>> {
		if let Some( ( found , _ ) ) = self.pages().get( &page.version ) {
			return Ok( Arc::clone( found ) );
		}
		let mut files = HashMap::new();
		for ( name , body ) in &page.files {
			files.insert( name.clone() , File::new( name , body.clone() )? );
		}
		let allowed = Allowed { hosts: page.allowed_hosts.clone() , wasm: page.is_wasm };
		let made = Arc::new( Page { files , saved: OnceLock::new() , allowed } );
		self.pages().insert( page.version , ( Arc::clone( &made ) , Instant::now() ) );
		Ok( made )
	}

	/// Forgets the versions that are not live, unless someone used one lately.
	pub fn sweep( &self , live: &HashSet<Uuid> ) {
		self.pages()
			.retain( |version , ( _ , used )| live.contains( version ) || used.elapsed() < OLD_LASTS );
	}

	/// The files of one version. A browser can still have a page open whose version is not live
	/// any more, and `load` reads that one again.
	///
	/// # Errors
	///
	/// Those of `load`.
	pub( super ) fn page(
		&self ,
		version: Uuid ,
		load: impl FnOnce() -> Result<Piece> ,
	) -> Result<Arc<Page>> {
		if let Some( ( page , used ) ) = self.pages().get_mut( &version ) {
			*used = Instant::now();
			return Ok( Arc::clone( page ) );
		}
		self.add( &load()? )
	}

	/// Answers with the shell's one HTML file.
	pub( super ) fn shell_page( &self , asked: &HeaderMap ) -> Response {
		self.stamp( self.shell_page.send( asked ) )
	}

	/// Answers with a page that loads itself again after a moment.
	pub( super ) fn closed_page( &self ) -> Response {
		let mut response = Response::new( self.closed_page.clone().into() );
		*response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
		let headers = response.headers_mut();
		headers.insert( CONTENT_TYPE , HeaderValue::from_static( "text/html; charset=utf-8" ) );
		headers.insert( REFRESH , HeaderValue::from_static( "3" ) );
		response
	}

	/// Answers with one file of the shell or of the library for pages, if there is
	/// one at the address. A shell that asks for one of another version has to start over,
	/// because its files would not fit together.
	pub( super ) fn own(
		&self ,
		path: &str ,
		query: Option<&str> ,
		asked: &HeaderMap ,
	) -> Option<Response> {
		let file = self.others.get( path )?;
		let wanted = query.and_then( |query| query.strip_prefix( "v=" ) );
		if wanted.is_none_or( |wanted| wanted.as_bytes() == self.version.as_bytes() ) {
			return Some( self.stamp( file.answer( asked ) ) );
		}
		let mut response = Response::new( Bytes::from_static( b"location.reload();\n" ).into() );
		if !file.kind.starts_with( "text/javascript" ) {
			response = Response::default();
			*response.status_mut() = StatusCode::CONFLICT;
		}
		response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( file.kind ) );
		Some( self.stamp( response ) )
	}

	fn stamp( &self , mut response: Response ) -> Response {
		response.headers_mut().insert( VERSION , self.version.clone() );
		response
	}
}

impl Page {
	/// Answers with one file. `path` is what the address has after the secret, and can only name
	/// one that was read before, so it never reaches the disk. The sites of the page go along,
	/// for the headers.
	pub( super ) fn answer(
		&self ,
		path: &str ,
		is_saved: bool ,
		asked: &HeaderMap ,
	) -> Option<Response> {
		let file = if is_saved {
			self.saved.get()?.as_ref()?
		} else {
			self.files.get( &decode( path )? )?
		};
		let mut response = file.answer( asked );
		response.extensions_mut().insert( self.allowed.clone() );
		Some( response )
	}

	/// Prepares what a browser keeps of the page. It takes a moment the first time.
	pub( super ) fn save( &self ) -> Result<()> {
		if self.saved.get().is_some() {
			return Ok( () );
		}
		let find = |name: &str| self.files.get( name ).map( |file| ( file.kind , &*file.body ) );
		let made = saved::Files( find ).page( self.allowed.wasm ).map( |made| made.to_string().into() );
		let made = made.map( |made| File::new( "saved.json" , made ) ).transpose()?;
		// Another request may have been faster, with the same.
		let _ = self.saved.set( made );
		Ok( () )
	}
}

/// The library for pages as addresses that have all of each file, for pages that a browser kept.
fn library_of( others: &HashMap<String , File> ) -> Json {
	let find = |name: &str| {
		others.get( &format!( "{LIBRARY_PREFIX}{name}" ) ).map( |file| ( file.kind , &*file.body ) )
	};
	let files = saved::Files( find );
	let all = others.iter().filter_map( |( address , file )| {
		let name = address.strip_prefix( LIBRARY_PREFIX ).filter( |name| !name.contains( '/' ) )?;
		let address = if file.kind.starts_with( "text/css" ) {
			saved::data( file.kind , files.styles( name , &file.body , 0 ).as_bytes() )
		} else {
			saved::data( file.kind , &file.body )
		};
		Some( ( name.to_owned() , address.into() ) )
	});
	Json::Object( all.collect() )
}

/// All files at once, so that a browser that keeps them never has some of another version. The
/// reader for codes is not among them, because it is large and most browsers have their own.
fn kept_of( others: &HashMap<String , File> , version: &str ) -> Json {
	let kept = others.iter().filter( |( address , _ )| !address.starts_with( CODE_READER ) );
	let files = kept.map( |( address , file )| {
		let body = Json::Text( STANDARD.encode( &file.body ) );
		( address.clone() , Json::List( vec![ file.kind.into() , body ] ) )
	});
	Json::object( [ ( "version" , version.into() ) , ( "files" , Json::Object( files.collect() ) ) ] )
}

/// Changes with every file, and with what a browser keeps along with them.
fn version_of( shell_page: &str , worker: &str , others: &HashMap<String , File> ) -> String {
	let files: BTreeMap<_ , _> =
		others.iter().map( |( address , file )| ( address , file.tag.as_bytes() ) ).collect();
	let mut all =
		format!( "{shell_page}\0{worker}\0{}\0{SHELL_PAGES:?}" , shell_policy( "" ) ).into_bytes();
	for ( address , tag ) in files {
		all.extend( [ b"\0" , address.as_bytes() , b"\0" , tag ].concat() );
	}
	file_tag( &all )
}

/// Puts the stylesheets that the host's own one imports in their places. A browser
/// would find out about them only once it has read the first, and ask for them then.
fn join_styles( source: &[ ( &str , &[ u8 ] ) ] , styles: &str ) -> Result<String> {
	let mut whole = String::new();
	for line in styles.lines() {
		let import =
			line.strip_prefix( "@import url(\"" ).and_then( |rest| rest.strip_suffix( "\");" ) );
		if let Some( path ) = import {
			let name = format!( "lib/{path}" );
			let ( _ , body ) = source
				.iter()
				.find( |( other , _ )| *other == name )
				.with_context( || format!( "{name} is missing" ) )?;
			// Addresses in it start from its own folder.
			let folder = path.rsplit_once( '/' ).map_or( "" , |( folder , _ )| folder );
			let fonts = format!( "url(\"{folder}/fonts/" );
			whole.push_str( &str::from_utf8( body )?.replace( "url(\"fonts/" , &fonts ) );
		} else {
			whole.push_str( line );
		}
		whole.push( '\n' );
	}
	Ok( whole )
}

/// Puts other files of the host into one, each in the place of a line that names it.
fn with_parts( source: &[ ( &str , &[ u8 ] ) ] , whole: &str , parts: &[ ( &str , &str ) ] ) -> Result<String> {
	let mut whole = whole.to_owned();
	for ( place , name ) in parts {
		let found = source.iter().find( |( other , _ )| other == name );
		let ( _ , part ) = found.with_context( || format!( "{name} is missing" ) )?;
		whole = whole.replacen( place , str::from_utf8( part )? , 1 );
	}
	Ok( whole )
}

/// The library for scripts, for whoever does not want to get it over the network.
///
/// # Errors
///
/// If the host was built without a part of it.
pub fn script_library() -> Result<String> {
	let found = OWN_FILES.iter().find( |( name , _ )| *name == FOR_SCRIPTS );
	let ( _ , body ) = found.with_context( || format!( "{FOR_SCRIPTS} is missing" ) )?;
	with_parts( OWN_FILES , str::from_utf8( body )? , ITS_PARTS )
}

/// The host's own texts, for what it says outside a browser.
///
/// # Errors
///
/// If they cannot be read.
pub fn own_texts() -> Result<Object> {
	let found = OWN_FILES.iter().find( |( name , _ )| *name == "config/language.yaml" );
	let ( _ , body ) = found.context( "the texts of the host" )?;
	Ok( language::read( str::from_utf8( body )? )? )
}

/// It has to do without any other file, because nobody gets one then.
fn write_closed( texts: &Object ) -> Bytes {
	let text = |name| match texts.get( name ) {
		Some( Json::Text( text ) ) => {
			text.replace( '&' , "&amp;" ).replace( '<' , "&lt;" ).replace( '"' , "&quot;" )
		}
		_ => String::new() ,
	};
	let ( title , line ) = ( text( "updating.heading" ) , text( "updating.body" ) );
	format!(
		"<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
		<meta name=\"viewport\" content=\"width=device-width\">\
		<meta name=\"color-scheme\" content=\"light dark\"><title>{title}</title>\
		<h1>{title}</h1><p>{line}</p>"
	)
	.into()
}

fn copy( body: &[ u8 ] ) -> Bytes {
	Bytes::copy_from_slice( body )
}

/// Turns the `%20` and the like of an address back into what they stand for. There is
/// nothing if one is broken or the result is not UTF-8.
pub( crate ) fn decode( path: &str ) -> Option<String> {
	let mut parts = path.split( '%' );
	let mut raw = parts.next()?.as_bytes().to_vec();
	for part in parts {
		let digits =
			part.get( ..2 ).filter( |two| two.bytes().all( |one| one.is_ascii_hexdigit() ) )?;
		raw.push( u8::from_str_radix( digits , 16 ).ok()? );
		raw.extend( &part.as_bytes()[ 2.. ] );
	}
	String::from_utf8( raw ).ok()
}

impl File {
	/// Sends the file, or says that the browser has it already.
	fn answer( &self , asked: &HeaderMap ) -> Response {
		let known = list( asked , &IF_NONE_MATCH ).any( |tag| tag.as_bytes() == self.tag.as_bytes() );
		let mut response = if known {
			let mut unchanged = Response::default();
			*unchanged.status_mut() = StatusCode::NOT_MODIFIED;
			unchanged
		} else {
			self.send( asked )
		};
		response.headers_mut().insert( ETAG , self.tag.clone() );
		response
	}

	fn new( name: &str , body: Bytes ) -> Result<Self> {
		let kind = kind_of( name );
		let mut packed = Vec::new();
		if is_text( kind ) {
			let mut packer = GzEncoder::new( packed , Compression::best() );
			packer.write_all( &body )?;
			packed = packer.finish()?;
		}
		let smaller = !packed.is_empty() && packed.len() < body.len() / 10 * 9;
		Ok( Self {
			kind ,
			tag: HeaderValue::from_str( &format!( "W/\"{}\"" , file_tag( &body ) ) )? ,
			body ,
			packed: smaller.then( || packed.into() ) ,
		})
	}

	fn send( &self , asked: &HeaderMap ) -> Response {
		let packed = self.packed.as_ref().filter( |_| takes_gzip( asked ) );
		let mut response = Response::new( packed.unwrap_or( &self.body ).clone().into() );
		let headers = response.headers_mut();
		headers.insert( CONTENT_TYPE , HeaderValue::from_static( self.kind ) );
		if self.packed.is_some() {
			headers.insert( VARY , HeaderValue::from_static( "Accept-Encoding" ) );
		}
		if packed.is_some() {
			headers.insert( CONTENT_ENCODING , HeaderValue::from_static( "gzip" ) );
		}
		response
	}
}

fn kind_of( name: &str ) -> &'static str {
	let ending = name.rsplit_once( '.' ).map_or( "" , |( _ , ending )| ending ).to_ascii_lowercase();
	match ending.as_str() {
		"html" => "text/html; charset=utf-8" ,
		"js" | "mjs" => "text/javascript; charset=utf-8" ,
		"css" => "text/css; charset=utf-8" ,
		"txt" | "md" | "yaml" => "text/plain; charset=utf-8" ,
		"json" | "map" => "application/json" ,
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
		_ => "application/octet-stream" ,
	}
}

/// Whether files of a kind get much smaller. Pictures and sounds are compressed
/// already.
fn is_text( kind: &str ) -> bool {
	kind.starts_with( "text/" )
		|| matches!( kind , "application/json" | "image/svg+xml" | "application/wasm" | "font/ttf" )
}

/// The parts of a header that is a list, from every line of it.
fn list<'a>( headers: &'a HeaderMap , name: &HeaderName ) -> impl Iterator<Item = &'a str> {
	let lines = headers.get_all( name ).into_iter().filter_map( |value| value.to_str().ok() );
	lines.flat_map( |line| line.split( ',' ) ).map( str::trim )
}

fn takes_gzip( asked: &HeaderMap ) -> bool {
	list( asked , &ACCEPT_ENCODING ).any( |part| {
		let ( name , weight ) = part.split_once( ';' ).unwrap_or( ( part , "q=1" ) );
		let weight = weight.trim().strip_prefix( "q=" ).and_then( |weight| weight.parse().ok() );
		name.trim().eq_ignore_ascii_case( "gzip" ) && weight.is_none_or( |weight: f32| weight > 0.0 )
	})
}
