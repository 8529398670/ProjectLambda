//! An app's own `config.yaml`.

use std::collections::{ BTreeMap , BTreeSet };

use super::{ App , Client , paths };
use crate::clients::is_place;
use crate::collections::Offline;
use crate::config::clean_address;
use crate::config::reader::{ Reader , Section };
use crate::encryption::Uuid;
use crate::names;
use crate::outside::Hosts;
use crate::pieces::{ PieceKind , Pieces , full_name , read_collections };
use crate::sites::Public;
use crate::yaml::{ self , Problem };

/// How many other links an app can show, and how long one can be, in bytes.
const MOST_LINKS: usize = 20;
const LONGEST_LINK: usize = 2000;

/// What a description can have, in characters.
const LONGEST_DESCRIPTION: usize = 500;

/// What the file is compared with.
pub( super ) struct Known<'a> {
	pub pieces: &'a Pieces ,
	/// Whether the app is added now. Then everything it names has to be live.
	pub is_new: bool ,
	/// By their short names.
	pub instances: &'a BTreeMap<String , Uuid> ,
	/// The host's own address.
	pub main: &'a str ,
	/// The slugs of the apps that have an address of their own, by the address.
	pub addresses: BTreeMap<String , String> ,
	/// The slugs of the apps that have a public site, by its address.
	pub sites: BTreeMap<String , String> ,
}

/// Whether the file says who has the app.
pub( super ) fn names_instances( text: &str ) -> bool {
	let reader = Reader::default();
	yaml::parse( text )
		.is_ok_and( |node| reader.open( "" , Some( &node ) ).keys().any( |( key , _ )| key == "instances" ) )
}

/// The names of who has the app, as the file has them.
pub( super ) fn list_of_instances( text: &str ) -> Vec<String> {
	let reader = Reader::default();
	let Ok( node ) = yaml::parse( text ) else { return Vec::new() };
	let named = reader.open( "" , Some( &node ) ).list( "instances" ).unwrap_or_default();
	named.into_iter().map( |( name , _ )| name ).collect()
}

/// Reads the file and finds everything it names, and gives the warnings too.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse( text: &str , known: &Known<'_> ) -> Result<( App , Vec<Problem> ) , Vec<Problem>> {
	let node = yaml::parse( text ).map_err( |problem| vec![ problem ] )?;
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );

	let name = names::clean( &top.text( "name" , "" ) ).unwrap_or_else( || {
		top.wrong( "name" , "must be a name of at most 80 characters" );
		String::new()
	});
	let slug = read_slug( &top , &name );
	let app = App {
		// A new one. Whoever knows that the app is there already puts in the one it has.
		id: Uuid::random() ,
		address: read_address( &top , known , &slug ) ,
		slug ,
		name ,
		icon: read_look( &top , "icon" , names::is_plain , "the name of an icon, such as check" ) ,
		color: read_look( &top , "color" , is_color , "a color in quotes, such as \"#3478f6\"" ) ,
		description: read_look(
			&top ,
			"description" ,
			is_description ,
			"a text of 1 to 500 characters" ,
		) ,
		listed: top.flag( "listed" , true ) ,
		links: read_links( &top ) ,
		offline: Offline::read( &top , "offline" , Offline::Edit ) ,
		instances: read_instances( &top , known.instances ) ,
		pages: read_pages( &top , known ) ,
		lambdas: read_lambdas( &top , known ) ,
		clients: read_clients( &top , known ) ,
		sites: BTreeMap::new() ,
	};
	let app = App { sites: read_sites( &top , known , &app ) , ..app };
	top.finish();
	let ( warnings , problems ) = reader.finish();
	if problems.is_empty() { Ok( ( app , warnings ) ) } else { Err( problems ) }
}

fn read_slug( top: &Section , name: &str ) -> String {
	let given = top.text( "slug" , "" );
	if top.line( "slug" ) > 0 {
		if names::short( &given ).as_ref() != Some( &given ) {
			top.wrong( "slug" , "can have only lowercase letters, digits and single dashes" );
		}
		return given;
	}
	names::short( name ).unwrap_or_else( || {
		// A wrong name was reported already.
		if !name.is_empty() {
			top.wrong( "slug" , "is missing, and none can be made from this name" );
		}
		String::new()
	})
}

/// Reads the app's own address, if it has one. It follows the rules of the host's own.
fn read_address( top: &Section , known: &Known<'_> , slug: &str ) -> Option<String> {
	if top.line( "address" ) == 0 {
		return None;
	}
	let secure = known.main.starts_with( "https://" );
	let address = clean_address( &top.text( "address" , "" ) )
		.filter( |address| address.starts_with( "https://" ) == secure );
	let Some( address ) = address else {
		let example = if secure { "https://todo.example.com" } else { "http://127.0.0.1:7363" };
		let help = format!(
			"must be an address of the app's own, such as {example}, with nothing after the name"
		);
		top.wrong( "address" , &help );
		return None;
	};
	if address == known.main {
		top.wrong( "address" , "is the host's own. Without one, the app is at it under its slug" );
	} else if let Some( other ) = known.addresses.get( &address ).filter( |other| *other != slug ) {
		top.wrong( "address" , &format!( "is that of the app {other} already" ) );
	} else if let Some( other ) = known.sites.get( &address ) {
		top.wrong( "address" , &format!( "is that of a public site of the app {other}" ) );
	}
	Some( address )
}

/// Reads one of the settings for how the app looks. One without a value is a mistake,
/// because that is what a color without quotes looks like: # starts a comment.
fn read_look( top: &Section , key: &str , good: fn( &str ) -> bool , what: &str ) -> Option<String> {
	if top.line( key ) == 0 {
		return None;
	}
	let value = top.text( key , "" );
	if !good( &value ) {
		top.wrong( key , &format!( "must be {what}" ) );
	}
	Some( value )
}

fn is_color( value: &str ) -> bool {
	let digits = value.strip_prefix( '#' ).unwrap_or_default();
	digits.len() == 6 && digits.bytes().all( |byte| byte.is_ascii_hexdigit() )
}

fn is_description( value: &str ) -> bool {
	!value.trim().is_empty() && value.chars().count() <= LONGEST_DESCRIPTION
}

fn read_instances( top: &Section , known: &BTreeMap<String , Uuid> ) -> Vec<Uuid> {
	let mut found = Vec::new();
	let named = top.list( "instances" ).unwrap_or_default();
	if named.is_empty() {
		top.wrong( "instances" , "must name at least one instance" );
	}
	for ( name , line ) in named {
		let message = match known.get( &name ) {
			None => format!( "there is no instance with the short name {name:?}" ) ,
			Some( id ) if found.contains( id ) => format!( "the instance {name} is there twice" ) ,
			Some( id ) => {
				found.push( *id );
				continue;
			}
		};
		top.reader().add( Problem { line , message } );
	}
	found
}

fn read_pages( top: &Section , known: &Known<'_> ) -> BTreeMap<String , Uuid> {
	let section = top.child( "pages" );
	let mut found = BTreeMap::new();
	if section.keys().next().is_none() {
		top.wrong( "pages" , "must have at least one page, such as /: tools/pages/todo-board" );
	}
	for ( path , _ ) in section.keys() {
		if let Err( what ) = paths::check( path ) {
			section.wrong( path , what );
		}
		match find( known , &section.text( path , "" ) , PieceKind::Page ) {
			Ok( page ) => drop( found.insert( path.to_owned() , page ) ) ,
			Err( reason ) => section.wrong( path , &format!( "is wrong: {reason}" ) ) ,
		}
	}
	found
}

fn read_lambdas( top: &Section , known: &Known<'_> ) -> Vec<Uuid> {
	let mut found = Vec::new();
	for ( name , line ) in top.list( "lambdas" ).unwrap_or_default() {
		match find( known , &name , PieceKind::Lambda ) {
			Ok( lambda ) => found.push( lambda ) ,
			Err( message ) => top.reader().add( Problem { line , message } ) ,
		}
	}
	found
}

/// Reads the other links to show with the app, by their names.
fn read_links( top: &Section ) -> Vec<( String , String )> {
	let section = top.child( "links" );
	let mut found = Vec::new();
	for ( name , _ ) in section.keys() {
		let address = section.text( name , "" );
		let is_web = [ "https://" , "http://" ].iter().any( |start| {
			address
				.strip_prefix( start )
				.is_some_and( |rest| !rest.is_empty() && !rest.starts_with( '/' ) )
		});
		// One of the host itself, such as another app.
		let is_here = address.starts_with( '/' ) && !address.starts_with( "//" );
		if names::clean( name ).as_deref() != Some( name ) {
			section.wrong( name , "is not a name of at most 80 characters" );
		}
		if !( is_web || is_here )
			|| address.len() > LONGEST_LINK
			|| !address.bytes().all( |byte| byte.is_ascii_graphic() && byte != b'\\' )
		{
			section.wrong( name , "must be an address such as https://example.com/board or /todo" );
		}
		found.push( ( name.to_owned() , address ) );
	}
	if found.len() > MOST_LINKS {
		top.wrong( "links" , &format!( "can have {MOST_LINKS} links at most" ) );
	}
	found
}

/// Reads the clients that run elsewhere, by their names.
fn read_clients( top: &Section , known: &Known<'_> ) -> BTreeMap<String , Client> {
	let section = top.child( "clients" );
	let mut found = BTreeMap::new();
	for ( name , line ) in section.keys() {
		if !names::is_plain( name ) {
			section.wrong( name , "is not a good name: only a-z, 0-9, - and _ can be in it" );
		}
		let own = section.child( name );
		let mut origins = Vec::new();
		for ( written , line ) in own.list( "origins" ).unwrap_or_default() {
			if is_place( &written , known.main ) {
				origins.push( written );
				continue;
			}
			let message = format!(
				"origins must hold https://addin.example.org, chrome-extension:// with the ID of an \
				 extension, moz-extension or program, not {written:?}"
			);
			top.reader().add( Problem { line , message } );
		}
		if own.line( "origins" ) == 0 {
			let message = format!( "the client {name} has no origins, which say where it runs" );
			top.reader().add( Problem { line , message } );
		}
		let ( collections , lambdas ) = ( read_collections( &own ) , read_lambdas( &own , known ) );
		found.insert( name.to_owned() , Client { origins , collections , lambdas } );
	}
	found
}

/// Reads the public sites, by their names.
fn read_sites( top: &Section , known: &Known<'_> , app: &App ) -> BTreeMap<String , Public> {
	let section = top.child( "sites" );
	let mut found = BTreeMap::<String , Public>::new();
	for ( name , _ ) in section.keys() {
		if !names::is_plain( name ) {
			section.wrong( name , "is not a good name: only a-z, 0-9, - and _ can be in it" );
		}
		let own = section.child( name );
		let secure = known.main.starts_with( "https://" );
		let address = clean_address( &own.text( "address" , "" ) )
			.filter( |address| address.starts_with( "https://" ) == secure );
		let address = address.unwrap_or_else( || {
			own.wrong(
				"address" ,
				if secure {
					"must be one of the site's own, such as https://blog.example.com"
				} else {
					"must be like http://localhost:7364, because the host has no https either"
				} ,
			);
			String::new()
		});
		let bare = |address: &str| {
			let name = address.split( "://" ).last().unwrap_or_default();
			name.split( ':' ).next().unwrap_or_default().to_owned()
		};
		// The site server knows them only by their names, without a port.
		let is_same = |other: &str| !address.is_empty() && bare( other ) == bare( &address );
		if secure && is_same( known.main ) || address == known.main {
			own.wrong( "address" , "is the host's own" );
		}
		let of_app = known.addresses.iter().find( |( other , _ )| is_same( other ) );
		if of_app.is_some() || app.address.as_deref().is_some_and( is_same ) {
			own.wrong( "address" , "is that of an app" );
		}
		let is_taken = found.values().any( |other| is_same( &other.address ) );
		if is_taken || known.sites.iter().any( |( other , slug )| is_same( other ) && *slug != app.slug )
		{
			own.wrong( "address" , "is that of another site" );
		}
		let instance = if own.has( "instance" ) {
			let named = known.instances.get( &own.text( "instance" , "" ) ).copied();
			named.filter( |id| app.instances.contains( id ) )
		} else if let [ only ] = app.instances[ .. ] {
			Some( only )
		} else {
			None
		};
		let instance = instance.unwrap_or_else( || {
			own.wrong( "instance" , "must be one of the instances of the app" );
			Uuid( [ 0; 16 ] )
		});
		let mut published_by = BTreeSet::new();
		for ( name , line ) in own.list( "published_by" ).unwrap_or_default() {
			match find( known , &name , PieceKind::Lambda ) {
				Ok( lambda ) => drop( published_by.insert( lambda ) ) ,
				Err( message ) => top.reader().add( Problem { line , message } ) ,
			}
		}
		if published_by.is_empty() {
			own.wrong( "published_by" , "must name the lambdas that may publish there" );
		}
		let mut hosts = Hosts::default();
		for ( written , line ) in own.list( "allowed_hosts" ).unwrap_or_default() {
			if let Err( wrong ) = hosts.add( &written ) {
				let message = format!( "allowed_hosts: {written:?} {wrong}" );
				top.reader().add( Problem { line , message } );
			}
		}
		let mut framed_by = BTreeSet::new();
		for ( written , line ) in own.list( "framed_by" ).unwrap_or_default() {
			if is_place( &written , "" ) && written.contains( "://" ) {
				framed_by.insert( written );
				continue;
			}
			let message = format!( "framed_by must hold https://example.org, not {written:?}" );
			top.reader().add( Problem { line , message } );
		}
		let allowed_hosts = hosts.names().collect();
		let site = Public { address , instance , published_by , allowed_hosts , framed_by };
		found.insert( name.to_owned() , site );
	}
	found
}

/// Finds a page or a lambda by the name that an app's file gives it.
fn find( known: &Known<'_> , written: &str , kind: PieceKind ) -> Result<Uuid , String> {
	let name = full_name( written , kind , None ).ok_or_else( || {
		format!( "{written:?} is not a name such as tools/{}/todo" , kind.parent() )
	})?;
	match known.pieces.find( &name , kind ) {
		Ok( piece ) => Ok( piece.id ) ,
		// It comes back when its folder does, or when a new version is good.
		Err( reason ) if known.is_new => Err( reason ) ,
		Err( reason ) => known.pieces.id_of( &name ).ok_or( reason ) ,
	}
}
