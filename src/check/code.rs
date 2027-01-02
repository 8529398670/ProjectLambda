//! What can be seen in the files of a page or a lambda without running them. None of it stops an
//! import, because only the browser or the lambda itself can say for sure.

use std::collections::{ BTreeMap , HashMap };
use std::sync::LazyLock;

use regex::{ Captures , Regex };

use super::html::{ self , Attribute , Tag };
use super::names;
use super::one::look_at_built;
use super::script::Script;
use crate::outside::Hosts;
use crate::pieces::{ Code , Declared , Note , PieceKind , Place , Read , full_name };
use crate::wire::Access;

/// Stands for the repo of a name that has none in front. No repo can have this name.
const OWN: &str = "own";

/// What is larger was made by a program, in bytes.
const LARGEST: usize = 1_000_000;

/// Folders with code that somebody else wrote, or that nothing runs.
const LEFT_OUT: [ &str; 5 ] = [ "vendor" , "node_modules" , "target" , "tests" , "test" ];

/// The verbs of docs that change nothing.
const READING: [ &str; 3 ] = [ "get" , "list" , "query" ];

fn regex( pattern: &str ) -> Regex {
	Regex::new( pattern ).expect( "every pattern here is tested" )
}

/// Words that do not work in a page, with what to do instead. The word is the first group.
static WORDS: LazyLock<Vec<( Regex , &str )>> = LazyLock::new( || {
	// Something of the browser, and not a part of something else.
	let global = r"(?:^|[^.\w$]|\b(?:window|self|globalThis)\.)";
	[
		(
			format!( r"(?m){global}(eval|Function)\s*\(" ) ,
			"the browser does not run code that is made from text. Write it as normal code" ,
		) ,
		(
			format!( r"(?m){global}(localStorage|sessionStorage|indexedDB)\b" ) ,
			"nothing can be saved in the browser here. Keep it in a doc" ,
		) ,
		(
			r"\bdocument\.(cookie)\b".to_owned() ,
			"a page has no cookies. Keep it in a doc, and get the person from host.me" ,
		) ,
		(
			r"\bnavigator\.(serviceWorker)\b".to_owned() ,
			"a page cannot have a service worker. Leave it out" ,
		) ,
		(
			r"\b((?:webkit)?RTCPeerConnection)\b".to_owned() ,
			"this can send data to any address, also past allowed_hosts. Leave it out unless the page \
			 is for calls" ,
		) ,
	]
	.map( |( pattern , says )| ( regex( &pattern ) , says ) )
	.into()
});

static TIMER: LazyLock<Regex> =
	LazyLock::new( || regex( r#"\bset(?:Timeout|Interval)\s*\(\s*["'`]"# ) );
static IMPORT: LazyLock<Regex> =
	LazyLock::new( || regex( r#"\b(?:from|import)\s*\(?\s*["'`]((?:https?:)?//[^"'`]*)"# ) );
static REQUEST: LazyLock<Regex> = LazyLock::new( || {
	regex(
		r#"\b(?:fetch|WebSocket|EventSource|sendBeacon)\s*\(\s*["'`]((?:(?:http|ws)s?:)?//[^"'`]*)"# ,
	)
});
/// A text in quotes, or the name of a constant.
const GIVEN: &str = r#"(?:["']([^"'\\\n]+)["']|([A-Za-z_$][\w$]*)\s*[,)])"#;
static CALL: LazyLock<Regex> = LazyLock::new( || regex( &format!( r"\bhost\.call\s*\(\s*{GIVEN}" ) ) );
static DOCS: LazyLock<Regex> =
	LazyLock::new( || regex( &format!( r"\bhost\.docs\.([a-zA-Z]+)\s*\(\s*{GIVEN}" ) ) );
static TEXT: LazyLock<Regex> = LazyLock::new( || {
	regex( r#"(?:\bhost\.text\s*\(|\.dataset\.i18n\s*=)\s*["']([^"'\\\n]+)["']\s*[,);\n]"# )
});
static CONSTANT: LazyLock<Regex> =
	LazyLock::new( || regex( r#"\bconst\s+([\w$]+)\s*=\s*["']([^"'\\\n]+)["']"# ) );
/// A change in a batch, or another verb that is sent as it is.
static VERB: LazyLock<Regex> = LazyLock::new( || {
	regex(
		r#"\bverb["']?\s*:\s*["']docs\.([a-z_]+)["'][^;]{0,200}?\bcollection["']?\s*:\s*["']([\w-]+)["']"# ,
	)
});
/// Where a page makes a group, and what shows that it saves docs in one.
static MAKES_GROUP: LazyLock<Regex> = LazyLock::new( || regex( r"\bhost\.groups\.create\s*\(" ) );
static IN_GROUP: LazyLock<Regex> =
	LazyLock::new( || regex( r"\bputInGroup\b|\bgroup\s*[:,}]|\bgroup_id\b" ) );
/// Where a page shares something, and what shows that it knows of people who may only look at it.
static SHARES: LazyLock<Regex> = LazyLock::new( || {
	regex( r"\bhost\.(?:share|docs\.share|groups\.(?:create|open)|links\.make)\s*\(" )
});
static KNOWS_RIGHTS: LazyLock<Regex> = LazyLock::new( || {
	regex(
		r"\.can\b|\{[^{}()]*\bcan\b[^{}()]*\}\s*=|\bdocs\.access\b|\bread_only\b|\bhost\.link\b|\bme\.role\b" ,
	)
});
/// Where a page sends a notification, and where it plans something.
static NOTIFIES: LazyLock<Regex> = LazyLock::new( || regex( r"\bhost\.notify\s*\(" ) );
static PLANS: LazyLock<Regex> = LazyLock::new( || regex( r"\bhost\.schedules\.save\s*\(\s*\{" ) );
/// What a notification says, if it is more than a fixed text: a variable, a text with something put
/// into it, or one of `language.yaml` with values.
static SAYS: LazyLock<Regex> = LazyLock::new( || {
	regex(
		r"(?x) [{,]\s* (?:title|text) \s*
		(?: [,}] | : \s* (?: `[^`]*\$\{ | host\.text\s*\(\s*[^,()]+, | ([A-Za-z_$][\w$.]*) ) )" ,
	)
});
static HAS_PLAIN: LazyLock<Regex> = LazyLock::new( || regex( r"[{,]\s*plain\s*[:,}]" ) );
static HAS_INPUT: LazyLock<Regex> = LazyLock::new( || regex( r"[{,]\s*(?:input\s*[:,}]|\.\.\.)" ) );
/// A schedule that opens nothing, or only adds.
static OPENS_NOTHING: LazyLock<Regex> = LazyLock::new( || {
	regex( r#"\bcollections\s*:\s*\{\s*(?:[\w$"'-]+\s*:\s*["']add["']\s*,?\s*)*\}"# )
});
/// The input of a verb in the code of a lambda, in any language. In a text the quotes can have a \.
static FIELD: LazyLock<Regex> = LazyLock::new( || {
	regex( r#"["'](collection|lambda)\\?["']\s*(?::|=>|,)\s*\\?["']([\w/-]+)\\?["']"# )
});
static ADDRESS: LazyLock<Regex> =
	LazyLock::new( || regex( r#"(?i)(?:url\(\s*["']?|@import\s+["'])((?:https?:)?//[^"')\s]*)"# ) );
static STYLE_COMMENT: LazyLock<Regex> = LazyLock::new( || regex( r"(?s)/\*.*?\*/" ) );

/// Looks through the code of a page or a lambda. `code` has the shared folders in it.
pub fn look( kind: PieceKind , code: &Code , read: &Read ) -> Vec<Note> {
	let mut found = Vec::new();
	let scripts: Vec<_> = code
		.files
		.iter()
		.filter( |( path , file )| path.ends_with( "js" ) && file.body.len() <= LARGEST )
		.filter_map( |( _ , file )| str::from_utf8( &file.body ).ok() )
		.collect();
	let shared = Shared::read( &scripts );
	for ( path , file ) in &code.files {
		let is_left_out =
			path.split( '/' ).any( |part| LEFT_OUT.contains( &part ) || part.starts_with( '.' ) );
		if is_left_out || file.body.len() > LARGEST {
			continue;
		}
		let Ok( text ) = str::from_utf8( &file.body ) else { continue };
		let mut look = Look { path , text , read , shared , found: Vec::new() };
		let end = path.rsplit_once( '.' ).map_or( "" , |( _ , end )| end );
		match ( kind , end ) {
			( PieceKind::Page , "html" | "htm" ) => look.html( &scripts ) ,
			( PieceKind::Page , "js" | "mjs" ) if !path.ends_with( ".min.js" ) => look.script() ,
			( PieceKind::Page , "css" ) => look.style() ,
			( PieceKind::Page , _ ) | ( _ , "md" | "yaml" | "yml" | "lock" | "toml" | "json" ) => {}
			( PieceKind::Lambda , _ ) => look.lambda() ,
		}
		found.append( &mut look.found );
	}
	if kind == PieceKind::Lambda {
		found.extend( look_at_built( code , &read.declared ) );
	}
	found.sort_by( |one , other| ( path_of( one ) , one.line ).cmp( &( path_of( other ) , other.line ) ) );
	found.dedup();
	found
}

/// Where the brackets of a call end that starts at a place. `code` has no texts, so none of them
/// is in one.
fn end_of_call( code: &str , at: usize ) -> usize {
	let mut open = 0;
	for ( index , byte ) in code.bytes().enumerate().skip( at ) {
		match byte {
			b'(' => open += 1 ,
			b')' if open == 1 => return index + 1 ,
			b')' => open -= 1 ,
			_ => {}
		}
	}
	code.len()
}

fn path_of( note: &Note ) -> &str {
	if let Place::File( path ) = &note.place { path } else { "" }
}

/// What all scripts of a page together do about other people.
#[ derive( Clone , Copy ) ]
struct Shared {
	saves_in_group: bool ,
	knows_rights: bool ,
}

impl Shared {
	fn read( scripts: &[ &str ] ) -> Self {
		let texts: Vec<_> = scripts.iter().map( |script| Script::read( script ).text ).collect();
		let any = |pattern: &Regex| texts.iter().any( |text| pattern.is_match( text ) );
		Self { saves_in_group: any( &IN_GROUP ) , knows_rights: any( &KNOWS_RIGHTS ) }
	}
}

struct Look<'a> {
	path: &'a str ,
	text: &'a str ,
	read: &'a Read ,
	shared: Shared ,
	found: Vec<Note> ,
}

impl Look<'_> {
	fn declared( &self ) -> &Declared {
		&self.read.declared
	}

	/// Says it where a page shares docs that it can change, if it never looks whether the person can.
	fn shares( &mut self , at: usize ) {
		let changes = self.declared().collections.values().any( |access| *access == Access::Write );
		if changes && !self.shared.knows_rights {
			self.say(
				at ,
				"it shares docs and never looks whether the person can change them. Look at can of the \
				 doc or of host.docs.access, take away what does not work, and say that it is read only" ,
			);
		}
	}

	/// Notes something at a place in the file, counted in bytes.
	fn say( &mut self , at: usize , message: impl Into<String> ) {
		let line = 1 + self.text.as_bytes()[ ..at ].iter().filter( |byte| **byte == b'\n' ).count();
		self.found.push( Note::new( Place::File( self.path.to_owned() ) , line , message ) );
	}

	fn html( &mut self , scripts: &[ &str ] ) {
		let tags = html::tags( self.text );
		for ( at , message ) in names::look( self.text , &tags , scripts ) {
			self.say( at , message );
		}
		for tag in tags {
			if tag.name == "script"
				&& tag.has_content
				&& tag.get( "src" ).is_none()
				&& is_run( &tag )
			{
				self.say(
					tag.at ,
					"the browser does not run a script that is in the HTML. Put it in a file of its own" ,
				);
			}
			if tag.name == "style" && tag.has_content {
				self.say(
					tag.at ,
					"the browser ignores a style that is in the HTML. Put it in a .css file" ,
				);
			}
			if tag.name == "host-share" {
				self.shares( tag.at );
			}
			if tag.name == "base" {
				self.say(
					tag.at ,
					"the browser ignores <base>. Write each address from the folder of this file" ,
				);
			}
			for one in &tag.attributes {
				self.attribute( &tag , one );
			}
		}
	}

	fn attribute( &mut self , tag: &Tag , one: &Attribute ) {
		let ( name , value ) = ( one.name.as_str() , one.value.trim() );
		if name.len() > 2
			&& name.starts_with( "on" )
			&& name.bytes().all( |byte| byte.is_ascii_lowercase() )
		{
			let event = &name[ 2.. ];
			self.say( one.at , format!( "the browser does not run {name} in the HTML. Use addEventListener( \"{event}\" , … ) in a script" ) );
		}
		if value.to_ascii_lowercase().starts_with( "javascript:" ) {
			self.say(
				one.at ,
				"the browser does not run javascript: addresses. Use a button and a script" ,
			);
			return;
		}
		if name == "style" {
			self.say(
				one.at ,
				"the browser ignores style in the HTML. Use a class and a .css file" ,
			);
		}
		if name == "data-i18n" && !value.is_empty() {
			self.names_text( one.at , value );
		}
		let loads = match &*tag.name {
			"script" | "img" | "audio" | "video" | "source" | "track" | "iframe" | "embed"
			| "input" => name == "src" || name == "poster" ,
			"object" => name == "data" ,
			"link" => name == "href" ,
			_ => false ,
		};
		if !loads || value.is_empty() || value.starts_with( "data:" ) || value.starts_with( "blob:" )
		{
			return;
		}
		if matches!( &*tag.name , "iframe" | "embed" | "object" ) {
			self.say(
				one.at ,
				format!( "the browser shows no <{}> in a page. Leave it out" , tag.name ) ,
			);
		} else if value.starts_with( "//" ) || value.contains( "://" ) {
			if tag.name == "script" {
				self.say(
					one.at ,
					"a script from another site never runs. Put the file in the folder of the page" ,
				);
			} else {
				self.names_site( one.at , value );
			}
		} else if !self.is_there( value ) {
			let help = if value.starts_with( '/' ) {
				"Addresses of the page's own files start without /"
			} else {
				"Add it, or see whether .gitignore leaves it out"
			};
			self.say( one.at , format!( "there is no file {value}. {help}" ) );
		}
	}

	/// Whether an address in the HTML leads to a file of the page or of the host.
	fn is_there( &self , address: &str ) -> bool {
		let address = address.split( [ '?' , '#' ] ).next().unwrap_or_default();
		if address.starts_with( "/_host/lib/" ) || address.contains( '%' ) || address.is_empty() {
			return true;
		}
		let mut parts: Vec<_> = self.path.split( '/' ).collect();
		parts.pop();
		for part in address.split( '/' ) {
			match part {
				"." => {}
				".." => drop( parts.pop() ) ,
				part => parts.push( part ) ,
			}
		}
		self.read.files.contains_key( &parts.join( "/" ) )
	}

	fn style( &mut self ) {
		let text = STYLE_COMMENT.replace_all( self.text , |part: &Captures| {
			part[ 0 ]
				.bytes()
				.map( |byte| if byte == b'\n' { '\n' } else { ' ' } )
				.collect::<String>()
		});
		for part in ADDRESS.captures_iter( &text ) {
			self.names_site( part.get_match().start() , &part[ 1 ] );
		}
	}

	fn script( &mut self ) {
		let Script { code , text } = Script::read( self.text );
		for ( word , says ) in WORDS.iter() {
			for part in word.captures_iter( &code ) {
				let name = part.get( 1 ).expect( "each has this group" );
				self.say( name.start() , format!( "{}: {says}" , name.as_str() ) );
			}
		}
		// What only looks like code, because it is in a text, is not in `code`.
		let is_code = |at: usize| code.as_bytes()[ at ] == text.as_bytes()[ at ];
		let starts = |pattern: &'static Regex| {
			let found = pattern.captures_iter( &text );
			found.map( |part| ( part.get_match().start() , part ) ).filter( |( at , _ )| is_code( *at ) )
		};
		for ( at , _ ) in starts( &TIMER ) {
			self.say(
				at ,
				"the browser does not run code that is made from text. Give the timer a function" ,
			);
		}
		for ( at , _ ) in starts( &IMPORT ) {
			self.say(
				at ,
				"a script from another site never runs. Put the file in the folder of the page" ,
			);
		}
		for ( at , part ) in starts( &REQUEST ) {
			self.names_site( at , &part[ 1 ] );
		}
		if let Some( ( at , _ ) ) = starts( &SHARES ).next() {
			self.shares( at );
		}
		if let Some( ( at , _ ) ) = starts( &MAKES_GROUP ).next().filter( |_| !self.shared.saves_in_group )
		{
			self.say(
				at ,
				"it makes a group and saves no doc in it, so the others get nothing. Give group to \
				 host.docs.create, or use host.docs.putInGroup" ,
			);
		}
		for ( at , _ ) in starts( &NOTIFIES ) {
			let given = &text[ at..end_of_call( &code , at ) ];
			let is_named = SAYS
				.captures_iter( given )
				.any( |part| part.get( 1 ).is_none_or( |name| name.as_str() != "host.text" ) );
			if is_named && !HAS_PLAIN.is_match( given ) {
				self.say(
					at ,
					"the host reads what a notification says, also if that comes from an end-to-end doc. \
					 Give plain too, with a text that names nothing" ,
				);
			}
		}
		for ( at , _ ) in starts( &PLANS ) {
			let given = &text[ at..end_of_call( &code , at ) ];
			if !HAS_INPUT.is_match( given ) && !OPENS_NOTHING.is_match( given ) {
				self.say(
					at ,
					"nobody is there when a schedule runs, so it opens no end-to-end docs. Give what it \
					 needs in input, or tell the owner which collections the host has to be able to open" ,
				);
			}
		}
		let mut constants: HashMap<&str , Option<&str>> = HashMap::new();
		for part in CONSTANT.captures_iter( &text ) {
			let ( _ , [ name , value ] ) = part.extract();
			// Two with one name are in different places, and either could be meant.
			constants
				.entry( name )
				.and_modify( |one| *one = one.filter( |one| *one == value ) )
				.or_insert( Some( value ) );
		}
		let given = |part: &Captures , first: usize| -> Option<String> {
			let constant = |name: regex::Match| constants.get( name.as_str() ).copied().flatten();
			let written = part.get( first ).map( |one| one.as_str() );
			Some( written.or_else( || part.get( first + 1 ).and_then( constant ) )?.to_owned() )
		};
		for ( at , part ) in starts( &CALL ) {
			if let Some( name ) = given( &part , 1 ) {
				self.names_lambda( at , &name );
			}
		}
		for ( at , part ) in starts( &DOCS ) {
			if let Some( name ) = given( &part , 2 ).filter( |_| &part[ 1 ] != "batch" ) {
				self.names_collection( at , &name , !READING.contains( &&part[ 1 ] ) );
			}
		}
		for ( at , part ) in starts( &VERB ) {
			self.names_collection( at , &part[ 2 ] , !READING.contains( &&part[ 1 ] ) );
		}
		for ( at , part ) in starts( &TEXT ) {
			self.names_text( at , &part[ 1 ] );
		}
	}

	/// Only names in the usual form can be seen in every language.
	fn lambda( &mut self ) {
		for part in FIELD.captures_iter( self.text ) {
			let at = part.get_match().start();
			let line = &self.text[ self.text[ ..at ].rfind( '\n' ).map_or( 0 , |end| end + 1 )..at ];
			if [ "#" , "//" , "*" ].iter().any( |start| line.trim_start().starts_with( start ) ) {
				continue;
			}
			match &part[ 1 ] {
				// Whether it is changed is not to be seen here.
				"collection" => self.names_collection( at , &part[ 2 ] , false ) ,
				_ if part[ 2 ].contains( "lambdas/" ) => self.names_lambda( at , &part[ 2 ] ) ,
				_ => {}
			}
		}
	}

	fn names_lambda( &mut self , at: usize , name: &str ) {
		// Names of this repo are in the list with the name of that in front, which is not known here.
		let is_listed = match full_name( name , PieceKind::Lambda , Some( OWN ) ) {
			None => {
				return self.say(
					at ,
					format!( "{name:?} is not the name of a lambda, such as lambdas/add-card" ) ,
				);
			}
			Some( full ) => self.declared().lambdas.iter().any( |one| {
				let own = full.strip_prefix( OWN ).filter( |_| full != name );
				own.map_or( *one == full , |short| one.ends_with( short ) )
			}) ,
		};
		if !is_listed {
			self.say(
				at ,
				format!(
					"it calls {name}, which is not in its list. Add it under lambdas in config.yaml"
				) ,
			);
		}
	}

	fn names_collection( &mut self , at: usize , name: &str , changes: bool ) {
		match self.declared().collections.get( name ) {
			None => {
				let access = if changes { "write" } else { "read" };
				self.say( at , format!( "it uses the collection {name}, which is not in its list. Add {name}: {access} under collections in config.yaml" ) );
			}
			Some( Access::Read ) if changes => {
				self.say(
					at ,
					format!(
						"it changes the collection {name}, which it can only read. Write {name}: write in config.yaml"
					) ,
				);
			}
			Some( _ ) => {}
		}
	}

	fn names_text( &mut self , at: usize , name: &str ) {
		if !self.read.texts.contains_key( name ) {
			self.say(
				at ,
				format!( "language.yaml has no text {name}, so nothing shows here. Add it" ) ,
			);
		}
	}

	fn names_site( &mut self , at: usize , address: &str ) {
		if let Some( problem ) = problem_with( address , &self.read.declared.allowed_hosts ) {
			self.say( at , problem );
		}
	}
}

/// Whether the browser runs what is in a script. It only keeps other kinds, such as JSON.
fn is_run( tag: &Tag ) -> bool {
	let kind =
		tag.get( "type" ).map( |one| one.value.trim().to_ascii_lowercase() ).unwrap_or_default();
	matches!( &*kind , "" | "module" | "importmap" | "speculationrules" )
		|| kind.ends_with( "javascript" )
}

/// Why a page cannot reach an address of another site.
fn problem_with( address: &str , hosts: &Hosts ) -> Option<String> {
	let ( scheme , rest ) = address.split_once( "//" )?;
	let site = rest.split( [ '/' , '?' , '#' ] ).next().unwrap_or_default().to_ascii_lowercase();
	// A part of it is only known when it runs.
	if site.is_empty() || site.contains( [ '$' , '{' ] ) {
		return None;
	}
	if matches!( scheme , "http:" | "ws:" ) {
		return Some( format!(
			"a page reaches other sites only over https and wss, so not {address}"
		));
	}
	let ( name , port ) = site
		.rsplit_once( ':' )
		.map_or( ( &*site , Some( 443 ) ) , |( name , port )| ( name , port.parse().ok() ) );
	let is_allowed = port.is_some_and( |port| hosts.have( name , port ) );
	( !is_allowed ).then( || {
		format!(
			"the browser does not let it reach {site}. Add {site} to allowed_hosts in config.yaml"
		)
	})
}

/// The files of the shared folders are listed by the names of those, such as `shared/cards`.
pub fn shared_name<'a>(
	path: &str ,
	shared: &'a BTreeMap<String , String> ,
) -> Option<( &'a str , usize )> {
	let last = path.strip_prefix( "shared/" )?.split( '/' ).next()?;
	Some( ( shared.get( last )? , "shared/".len() + last.len() ) )
}
