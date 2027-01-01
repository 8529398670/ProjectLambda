//! Makes an export. Everything is read at one moment and gets into databases of its own first, so
//! the host goes on as usual while the file is written.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs::{ self , File };
use std::io::{ self , Write };
use std::path::{ Path , PathBuf };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use jiff::Timestamp;

use super::{
	ABOUT , APP , About , HOST_RECORDS , INSTANCE , Of , OfAccount , OfApp , OfCollection , OfPiece , Room ,
};
use crate::apps::{ Apps , Contents };
use crate::attached;
use crate::backup::moment::{ self , Part };
use crate::backup::outgoing::Outgoing;
use crate::backup::{ Held , What };
use crate::config::edit;
use crate::docs::{ self , Chosen };
use crate::encryption::{ FileSealer , HostKeys , Key , Uuid , sealed_size };
use crate::people::{ self , Instance , Member , People };
use crate::pieces::records;
use crate::store::{ Database , HOST_FILE , PIECES , Snapshot , at_one_moment };

/// How long the databases may be too busy.
const LONGEST_WAIT: Duration = Duration::from_secs( 30 );
/// How often it is tried again because a file was deleted for good at that moment.
const TRIES: usize = 5;

/// What to put into an export.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Wanted {
	/// The slug of an app, with its code, its settings and all of its docs.
	pub app: Option<String> ,
	/// The names of whole collections.
	pub collections: BTreeSet<String> ,
	/// The IDs of single docs, by the name of their collection.
	pub docs: BTreeMap<String , BTreeSet<String>> ,
	/// Whose data it is. Without one it is the first that has the app, or the first there is.
	pub instance: Option<Uuid> ,
	/// The account of which only the own docs go along, whatever else is wanted.
	pub account: Option<Uuid> ,
}

/// One that is ready to be written.
pub struct Export {
	pub about: About ,
	/// What comes after that, in the same order.
	parts: Vec<From> ,
	/// It goes after the databases in it.
	_room: Room ,
}

enum From {
	Text( Vec<u8> ) ,
	Records( Box<Part> ) ,
	File( PathBuf ) ,
}

/// A file that belongs to it was deleted for good since its moment.
struct Gone;

impl Export {
	/// Reads what is wanted. `folder` is made for it, and goes with it.
	///
	/// # Errors
	///
	/// If something of it is not there, and those of the disk.
	pub fn gather(
		people: &People ,
		apps: &Apps ,
		data_dir: &Path ,
		wanted: &Wanted ,
		folder: &Path ,
	) -> Result<Self> {
		let member = wanted.account.map( |id| people.member_in( id ) ).transpose()?;
		let app = match &wanted.app {
			Some( slug ) if member.is_none() => {
				let found = apps.contents( slug , wanted.instance )?;
				Some( found.with_context( || format!( "there is no app {slug}" ) )? )
			}
			_ => None ,
		};
		let names = people.instance_names();
		let instance = match ( &app , &member ) {
			( Some( app ) , _ ) => Some( app.instance ) ,
			( None , Some( member ) ) => Some( member.instance ) ,
			_ => wanted.instance.or_else( || names.values().next().copied() ) ,
		};
		let instance = instance.and_then( |id| people.instance( id ) );
		let instance = instance.context( "the host has no instance yet" )?;
		let source = Source { people , data_dir , wanted , app , member , instance: &instance };
		for _ in 0..TRIES {
			if let Ok( made ) = source.gather( Room::new( folder.to_owned() )? )? {
				return Ok( made );
			}
		}
		bail!( "files are being deleted all the time. Try again later" )
	}

	/// How large the sealed file will be, when it is for a passphrase.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		let about = serde_json::to_vec( &self.about ).map_or( 0 , |about| about.len() as u64 );
		let sizes = self.about.parts.iter().map( |( _ , size )| *size );
		let content = moment::tar_size( sizes.chain( [ about ] ) );
		sealed_size( content ) - crate::encryption::START_SIZE as u64
			+ crate::encryption::PHRASE_START_SIZE as u64
	}

	/// Writes it, sealed.
	///
	/// # Errors
	///
	/// Those of `out`, and those of the disk.
	pub fn write( &self , sealer: ( FileSealer , Vec<u8> ) , out: &mut dyn Write ) -> Result<()> {
		let mut out = Outgoing::sealed( out , sealer )?;
		let about = serde_json::to_vec( &self.about )?;
		moment::entry( &mut out , ABOUT , about.len() as u64 , |out| Ok( out.write_all( &about )? ) )?;
		for ( ( name , size ) , from ) in self.about.parts.iter().zip( &self.parts ) {
			moment::entry( &mut out , name , *size , |out| match from {
				From::Text( text ) => Ok( out.write_all( text )? ) ,
				From::Records( part ) => part.each( |record| Ok( out.write_all( record )? ) ) ,
				From::File( path ) => {
					let copied = io::copy( &mut File::open( path )? , out )?;
					ensure!( copied == *size , "{name} is not as large as it was" );
					Ok( () )
				}
			})?;
		}
		moment::end( &mut out )?;
		out.end()?;
		Ok( () )
	}
}

struct Source<'a> {
	people: &'a People ,
	data_dir: &'a Path ,
	wanted: &'a Wanted ,
	app: Option<Contents> ,
	member: Option<Member> ,
	instance: &'a Instance ,
}

impl Source<'_> {
	fn gather( &self , room: Room ) -> Result<Result<Export , Gone>> {
		let host = self.people.database();
		// What is deleted meanwhile still belongs to it.
		let held = Held::begin( self.data_dir )?;
		let taken = at_one_moment( &[ host , &self.instance.database ] , LONGEST_WAIT , || {
			Ok( Timestamp::now() )
		})?;
		let ( snapshots , at ) = taken.context( "the host is too busy. Try again later" )?;
		let [ host , own ] = &snapshots[ .. ] else { bail!( "two databases have two moments" ) };

		let ( collections , texts , chosen ) = self.choose( own )?;
		let secret = Key::random();
		let keys = HostKeys::new( secret.clone() );
		let new_keys = keys.instance( self.instance.id );
		let new_own = Database::open_instance( room.path() , self.instance.id , &new_keys )?;
		let files = docs::copy_some( own.tx() , &new_own , &self.instance.keys , &new_keys , &chosen )?;
		let mut owner = people::along( host.tx() , self.instance.id )?;
		if let Some( member ) = &self.member {
			let person = self.people.person_of_account( member.id )?;
			owner = owner.only( person.context( "the account is gone" )? );
		}
		let new_host = Database::open_host( room.path() , &keys )?;
		let goes =
			|bucket , place: &[ u8 ]| HOST_RECORDS.contains( &bucket ) && owner.has( bucket , place );
		host.tx().write_anew( &new_host , goes , |_| Ok( () ) )?;

		let pieces = self.pieces( host )?;
		let mut about = About {
			id: Uuid::random() ,
			at ,
			commit: crate::COMMIT.to_owned() ,
			secret: secret.to_hex().to_string() ,
			instance: Of { id: self.instance.id , name: self.instance.name() } ,
			owner ,
			account: self
				.member
				.as_ref()
				.map( |one| OfAccount { id: one.id , name: one.name.clone() } ) ,
			app: self.app.as_ref().map( |app| OfApp {
				id: app.id ,
				slug: app.slug.clone() ,
				name: app.name.clone() ,
			}) ,
			collections ,
			pieces ,
			secrets: self.app.iter().flat_map( |app| app.secrets.iter().cloned() ).collect() ,
			parts: Vec::new() ,
		};

		let names = about.names( &files.iter().map( |( id , _ )| *id ).collect::<Vec<_>>() );
		let ( mut texts , sizes ) =
			( texts.into_iter() , files.into_iter().collect::<BTreeMap<_ , _>>() );
		let mut parts = Vec::new();
		for name in names {
			let ( size , from ) = if name == APP {
				let text = self.app.as_ref().map( |app| app.text.as_str() ).unwrap_or_default();
				// A public address belongs to the host that it leads to.
				let text = edit::change( text , &[ "sites" ] , None )?;
				( text.len() as u64 , From::Text( text.into_bytes() ) )
			} else if name.starts_with( "collections/" ) {
				let text = texts.next().context( "a collection has no settings" )?;
				( text.len() as u64 , From::Text( text.into_bytes() ) )
			} else if name == HOST_FILE || name == INSTANCE {
				let database = if name == HOST_FILE { &new_host } else { &new_own };
				let part = Part::whole( database )?;
				( part.size() , From::Records( Box::new( part ) ) )
			} else {
				let ( from , size ) = if let Some( id ) = name.strip_prefix( "files/" ) {
					let id: Uuid = id.parse()?;
					let folder = attached::folder_of( self.data_dir , self.instance.id );
					( folder.join( id.to_string() ) , sizes.get( &id ).copied() )
				} else {
					( self.data_dir.join( &name ) , None )
				};
				let path = room.path().join( &name );
				let what = match name.split_once( '/' ) {
					Some( ( "files" , id ) ) => {
						Some( What::File { instance: self.instance.id , id: id.parse()? } )
					}
					Some( ( "versions" , id ) ) => {
						id.trim_end_matches( ".tar" ).parse().ok().map( What::Version )
					}
					_ => None ,
				};
				let is_there = hold( &from , &path )?
					|| match what.and_then( |what| held.path( &what ) ) {
						Some( kept ) => hold( &kept , &path )? ,
						None => false ,
					};
				if !is_there {
					return Ok( Err( Gone ) );
				}
				let found = fs::metadata( &path )?.len();
				ensure!( size.is_none_or( |size| size == found ) , "{} is damaged" , from.display() );
				( found , From::File( path ) )
			};
			about.parts.push( ( name , size ) );
			parts.push( from );
		}
		Ok( Ok( Export { about , parts , _room: room } ) )
	}

	/// The collections with their settings, and which docs of them go along.
	fn choose( &self , own: &Snapshot ) -> Result<( Vec<OfCollection> , Vec<String> , Chosen )> {
		let mut wanted: BTreeMap<&str , Option<BTreeSet<Uuid>>> = BTreeMap::new();
		let of_app = self.app.iter().flat_map( |app| &app.collections );
		for name in of_app.chain( &self.wanted.collections ) {
			wanted.insert( name , None );
		}
		for ( name , ids ) in &self.wanted.docs {
			let id = self.find( name )?.id;
			let docs = wanted.entry( name ).or_insert_with( || Some( BTreeSet::new() ) );
			let Some( docs ) = docs else { continue };
			for one in ids {
				let doc = docs::find_in( own.tx() , self.instance , id , one )?;
				docs.insert( doc.with_context( || format!( "there is no doc {one} in {name}" ) )? );
			}
		}
		let of_account = self.docs_of_account( own )?;
		if self.member.is_some() {
			wanted =
				of_account.iter().map( |( name , docs )| ( &**name , Some( docs.clone() ) ) ).collect();
		}
		let app = self.app.as_ref().map( |app| app.id );
		let mut chosen = Chosen { docs: BTreeMap::new() , app };
		let ( mut collections , mut texts ) = ( Vec::new() , Vec::new() );
		for ( name , docs ) in wanted {
			let found = self.find( name )?;
			texts.push( self.instance.collections.text( found.id )? );
			let has_docs = !found.keep.is_throwaway;
			if has_docs {
				chosen.docs.insert( found.id , docs );
			}
			collections.push( OfCollection { id: found.id , name: name.to_owned() , has_docs } );
		}
		ensure!( !collections.is_empty() || app.is_some() , "there is nothing to export" );
		Ok( ( collections , texts , chosen ) )
	}

	/// The own docs of the account that it is for, by the name of their collection.
	fn docs_of_account( &self , own: &Snapshot ) -> Result<BTreeMap<String , BTreeSet<Uuid>>> {
		let mut found = BTreeMap::new();
		let Some( member ) = &self.member else { return Ok( found ) };
		for one in self.instance.collections.all() {
			if one.keep.is_throwaway {
				continue;
			}
			let docs = docs::owned_in( own.tx() , one.id , member.id )?;
			if !docs.is_empty() {
				found.insert( one.name.clone() , docs );
			}
		}
		Ok( found )
	}

	fn find( &self , name: &str ) -> Result<std::sync::Arc<crate::collections::Collection>> {
		let found = self.instance.collections.find( name );
		found.with_context( || format!( "there is no collection {name}" ) )
	}

	/// What is live of the app's pages and lambdas.
	fn pieces( &self , host: &Snapshot ) -> Result<Vec<OfPiece>> {
		let mut found = Vec::new();
		for id in self.app.iter().flat_map( |app| &app.pieces ) {
			let record: records::Record =
				host.tx().get( PIECES , id.as_bytes() )?.context( "a page or lambda is gone" )?;
			let live =
				record.live.with_context( || format!( "{} is not live" , record.folder() ) )?;
			let version = records::version( host.tx() , *id , live )?;
			let version =
				version.with_context( || format!( "{} has no version" , record.folder() ) )?;
			found.push( OfPiece {
				repo: record.repo ,
				path: record.path ,
				kind: record.kind ,
				version: live ,
				commit: version.commit ,
				defaults: version.defaults ,
			});
		}
		Ok( found )
	}
}

/// Gives a file a second name, so that it stays as long as it is needed. It says whether it was
/// still there.
fn hold( from: &Path , to: &Path ) -> Result<bool> {
	crate::store::private_folder( to.parent().context( "it has no folder" )? )?;
	let held = match fs::hard_link( from , to ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => fs::copy( from , to ).map( drop ) ,
		held => held ,
	};
	match held {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => Ok( false ) ,
		held => held.map( |()| true ).with_context( || from.display().to_string() ) ,
	}
}
