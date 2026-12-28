//! What each site has, as the host wrote it down.

use std::collections::{ BTreeMap , HashMap };
use std::fs;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , RwLock };
use std::time::SystemTime;

use anyhow::{ Context as _ , Result , ensure };
use serde::Deserialize;

/// The page for whatever is not there.
const MISSING: &str = "404.html";

#[ derive( Debug , Deserialize ) ]
pub struct Site {
	/// The `Content-Security-Policy` of every page.
	pub policy: String ,
	/// What the host looks for to see whether the address leads here.
	#[ serde( default ) ]
	pub probe: Option<String> ,
	/// By their paths, without a slash in front.
	pub files: BTreeMap<String , File> ,
	#[ serde( default ) ]
	pub parts: BTreeMap<String , Part> ,
	/// From a path to another one, or to another site.
	#[ serde( default ) ]
	pub redirects: BTreeMap<String , String> ,
}

#[ derive( Debug , Deserialize ) ]
pub struct File {
	/// The hash of what is in it, which is its name in the folder.
	pub file: String ,
	/// For `Content-Type`.
	pub kind: String ,
	pub size: u64 ,
	/// Another one as soon as anything in it is another, with the parts.
	pub tag: String ,
	/// The size of the same in gzip, if that is there.
	#[ serde( default ) ]
	pub zipped: Option<u64> ,
	/// Where a part goes in place of what is there: from, to and its name.
	#[ serde( default ) ]
	pub marks: Vec<( u64 , u64 , String )> ,
	#[ serde( default ) ]
	pub download: bool ,
	/// Whether search engines are told to leave it out.
	#[ serde( default ) ]
	pub unlisted: bool ,
}

#[ derive( Debug , Deserialize ) ]
pub struct Part {
	pub file: String ,
	pub size: u64 ,
}

/// What a path leads to.
#[ derive( Debug ) ]
pub enum Found<'a> {
	File( &'a File ) ,
	To( String ) ,
	Missing( Option<&'a File> ) ,
}

fn is_hash( name: &str ) -> bool {
	( 40..=64 ).contains( &name.len() )
		&& name.bytes().all( |byte| byte.is_ascii_alphanumeric() || b"-_".contains( &byte ) )
}

fn is_header( text: &str ) -> bool {
	!text.is_empty() && text.bytes().all( |byte| ( b' '..=b'~' ).contains( &byte ) )
}

impl Site {
	/// Reads one, and refuses one that this program could not hand out.
	pub fn read( text: &[ u8 ] ) -> Result<Self> {
		let site: Self = serde_json::from_slice( text )?;
		ensure!( is_header( &site.policy ) , "its policy" );
		for ( path , file ) in &site.files {
			ensure!( is_hash( &file.file ) , "the file of {path}" );
			ensure!( is_header( &file.kind ) && is_header( &file.tag ) , "the headers of {path}" );
			ensure!( !file.tag.contains( '"' ) , "the tag of {path}" );
			let mut at = 0;
			for ( from , to , part ) in &file.marks {
				ensure!( at <= *from && from <= to && *to <= file.size , "the marks of {path}" );
				ensure!( site.parts.contains_key( part ) , "the part {part} of {path}" );
				at = *to;
			}
		}
		for ( name , part ) in &site.parts {
			ensure!( is_hash( &part.file ) , "the part {name}" );
		}
		ensure!( site.redirects.values().all( |to| is_header( to ) ) , "its redirects" );
		Ok( site )
	}

	/// Finds what a path of a request leads to.
	pub fn find( &self , path: &str ) -> Found<'_> {
		let missing = || Found::Missing( self.files.get( MISSING ) );
		let Some( name ) = decoded( path ) else { return missing() };
		let Some( name ) = name.strip_prefix( '/' ) else { return missing() };
		let bare = name.strip_suffix( '/' ).unwrap_or( name );
		let is_folder = name.is_empty() || name.ends_with( '/' );
		let own = if is_folder { format!( "{name}index.html" ) } else { name.to_owned() };
		if let Some( file ) = self.files.get( &own ) {
			return Found::File( file );
		}
		if let Some( to ) = self.redirects.get( bare ) {
			return Found::To( to.clone() );
		}
		if !is_folder {
			if let Some( file ) = self.files.get( &format!( "{name}.html" ) ) {
				return Found::File( file );
			}
			// What a page there links to is meant from inside the folder.
			if self.files.contains_key( &format!( "{name}/index.html" ) ) {
				return Found::To( format!( "/{name}/" ) );
			}
		}
		missing()
	}
}

/// Turns the `%` codes into letters, once.
fn decoded( path: &str ) -> Option<String> {
	if !path.contains( '%' ) {
		return Some( path.to_owned() );
	}
	let mut out = Vec::with_capacity( path.len() );
	let mut bytes = path.bytes();
	while let Some( byte ) = bytes.next() {
		out.push( if byte == b'%' {
			let mut digit = || char::from( bytes.next()? ).to_digit( 16 );
			u8::try_from( digit()? * 16 + digit()? ).ok()?
		} else {
			byte
		});
	}
	String::from_utf8( out ).ok()
}

/// How a list looked on the disk when it was read.
type Stamp = ( u64 , Option<SystemTime> );

/// A site, if any list of it could be read, and which list came last.
type Known = ( Stamp , Option<Arc<Site>> );

/// All sites, by the names of their addresses.
pub struct Sites {
	pub folder: PathBuf ,
	all: RwLock<HashMap<String , Known>> ,
}

impl Sites {
	pub fn open( folder: PathBuf ) -> Self {
		let sites = Self { folder , all: RwLock::default() };
		sites.look();
		sites
	}

	pub fn at( &self , name: &str ) -> Option<Arc<Site>> {
		self.all.read().unwrap().get( name ).and_then( |( _ , site )| site.clone() )
	}

	pub fn path_of( &self , hash: &str , is_zipped: bool ) -> PathBuf {
		self.folder.join( "files" ).join( format!( "{hash}{}" , if is_zipped { ".gz" } else { "" } ) )
	}

	/// Reads the lists that changed. One that cannot be read leaves the site as it was.
	pub fn look( &self ) {
		let found = match list( &self.folder ) {
			Ok( found ) => found ,
			Err( error ) => return eprintln!( "[sites] the folder cannot be read: {error:#}" ) ,
		};
		if self.all.read().unwrap().keys().any( |name| !found.contains_key( name ) ) {
			self.all.write().unwrap().retain( |name , _| found.contains_key( name ) );
		}
		for ( name , ( stamp , path ) ) in found {
			let before = self.all.read().unwrap().get( &name ).cloned();
			if before.as_ref().is_some_and( |( old , _ )| *old == stamp ) {
				continue;
			}
			let read = fs::read( &path ).map_err( Into::into ).and_then( |text| Site::read( &text ) );
			let site = match read {
				Ok( site ) => {
					println!( "[sites] {name} has {} files" , site.files.len() );
					Some( Arc::new( site ) )
				}
				Err( error ) => {
					eprintln!(
						"[sites] {name} stays as it is, because of its new list: {error:#}"
					);
					before.and_then( |( _ , site )| site )
				}
			};
			self.all.write().unwrap().insert( name , ( stamp , site ) );
		}
	}
}

/// The lists that are there, by the names of their sites.
fn list( folder: &Path ) -> Result<HashMap<String , ( Stamp , PathBuf )>> {
	let mut found = HashMap::new();
	for entry in fs::read_dir( folder ).with_context( || folder.display().to_string() )? {
		let entry = entry?;
		let name = entry.file_name().into_string().unwrap_or_default();
		let Some( name ) = name.strip_suffix( ".json" ) else { continue };
		// It can have gone just now.
		let Ok( about ) = entry.metadata() else { continue };
		found.insert( name.to_owned() , ( ( about.len() , about.modified().ok() ) , entry.path() ) );
	}
	Ok( found )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	pub const HASH: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

	fn site( more: &str ) -> String {
		let file = |more: &str| {
			format!( r#"{{"file":"{HASH}","kind":"text/html","size":100,"tag":"a"{more}}}"# )
		};
		let files = [ "index.html" , "about.html" , "blog/index.html" , "a.txt" , "404.html" ]
			.map( |name| format!( "\"{name}\":{}" , file( "" ) ) )
			.join( "," );
		format!(
			r#"{{"policy":"x","files":{{{files},"marked":{}}},
			"parts":{{"menu":{{"file":"{HASH}","size":3}}}},
			"redirects":{{"old":"/about","out":"https://b.example/"}}{more}}}"# ,
			file( r#","marks":[[1,5,"menu"],[5,9,"menu"]]"# )
		)
	}

	#[ test ]
	fn where_a_path_leads() {
		let site = Site::read( site( "" ).as_bytes() ).unwrap();
		let shown = |path: &str| match site.find( path ) {
			Found::File( _ ) => "file".to_owned() ,
			Found::To( to ) => to ,
			Found::Missing( file ) => format!( "missing {}" , file.is_some() ) ,
		};
		for ( path , want ) in [
			( "/" , "file" ) ,
			( "/index.html" , "file" ) ,
			( "/about" , "file" ) ,
			( "/%61bout" , "file" ) ,
			( "/blog" , "/blog/" ) ,
			( "/blog/" , "file" ) ,
			( "/old" , "/about" ) ,
			( "/old/" , "/about" ) ,
			( "/out" , "https://b.example/" ) ,
			( "/about/" , "missing true" ) ,
			( "/../a.txt" , "missing true" ) ,
			( "/%2e%2e/a.txt" , "missing true" ) ,
			( "/%252e" , "missing true" ) ,
			( "/%zz" , "missing true" ) ,
			( "/%" , "missing true" ) ,
			( "/%ff" , "missing true" ) ,
			( "//index.html" , "missing true" ) ,
			( "/a.txt%00" , "missing true" ) ,
			( "*" , "missing true" ) ,
			( "" , "missing true" ) ,
		] {
			assert_eq!( shown( path ) , want , "{path}" );
		}
	}

	#[ test ]
	fn a_list_that_is_wrong() {
		for ( from , to ) in [
			( HASH , "../../etc/passwd" ) ,
			( "\"x\"" , "\"x\\r\\nSet-Cookie: a\"" ) ,
			( "[1,5" , "[7,5" ) ,
			( "[5,9" , "[4,9" ) ,
			( "[5,9" , "[5,900" ) ,
			( "[5,9,\"menu\"" , "[5,9,\"other\"" ) ,
			( "\"/about\"" , "\"/a\\nb\"" ) ,
		] {
			let text = site( "" ).replacen( from , to , 1 );
			assert!( Site::read( text.as_bytes() ).is_err() , "{to}" );
		}
	}

	#[ test ]
	fn a_new_list_and_a_broken_one() {
		let folder = tempfile::tempdir().unwrap();
		let write = |text: &str| {
			fs::write( folder.path().join( "new" ) , text ).unwrap();
			fs::rename( folder.path().join( "new" ) , folder.path().join( "a.example.json" ) ).unwrap();
		};
		let sites = Sites::open( folder.path().to_owned() );
		assert!( sites.at( "a.example" ).is_none() );
		write( &site( "" ) );
		sites.look();
		assert!( sites.at( "a.example" ).unwrap().probe.is_none() );
		write( "{" );
		sites.look();
		assert_eq!( sites.at( "a.example" ).unwrap().files.len() , 6 );
		write( &site( r#","probe":"p""# ) );
		sites.look();
		assert_eq!( sites.at( "a.example" ).unwrap().probe.as_deref() , Some( "p" ) );
		fs::remove_file( folder.path().join( "a.example.json" ) ).unwrap();
		sites.look();
		assert!( sites.at( "a.example" ).is_none() );
	}
}
