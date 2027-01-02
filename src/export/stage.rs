//! Opens an export into a folder of its own, where everything about it is checked before the host
//! takes any of it. Whoever made the file may have wanted to do harm, so it can have exactly what
//! it says about itself, in that order.

use std::collections::{ BTreeMap , HashSet };
use std::fs::{ self , OpenOptions };
use std::io::{ self , Read };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{ Path , PathBuf };

use anyhow::{ Context as _ , Result , bail , ensure };
use tar::EntryType;

use super::{ ABOUT , APP , About , HOST_RECORDS , INSTANCE , INSTANCE_RECORDS , Room };
use crate::attached;
use crate::carry::went::Ways;
use crate::collections;
use crate::docs::check::check_all;
use crate::encryption::{ HostKeys , Key , SealedKind , Uuid };
use crate::owner::{ self , Whose };
use crate::people::{ self , Instance };
use crate::pieces::{ Code , version_of };
use crate::restore::import;
use crate::restore::open::Opened;
use crate::store::{ Bucket , Database , HOST_FILE , instance_dir , private_folder };

/// The most that it can say about itself, and that one file of settings has, in bytes.
const LONGEST_ABOUT: u64 = 64_000_000;
const LONGEST_TEXT: u64 = 1_000_000;

/// One that was opened and checked.
pub struct Stage {
	pub about: About ,
	/// The records about the owner.
	pub host: Database ,
	/// The instance in it.
	pub instance: Instance ,
	/// The app's `config.yaml`, if it has one.
	pub app: Option<String> ,
	/// The settings of each collection.
	pub collections: BTreeMap<Uuid , String> ,
	folder: PathBuf ,
}

impl Stage {
	/// Opens one again that `unpack` has left in a folder.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open( folder: &Path , about: About ) -> Result<Self> {
		let keys = keys_of( &about )?;
		let host = Database::open_host( folder , &keys )?;
		let instance = Instance::at( folder , ( about.instance.id , &about.instance.name ) , &keys )?;
		let app = about.app.as_ref().map( |_| fs::read_to_string( folder.join( APP ) ) ).transpose()?;
		let mut collections = BTreeMap::new();
		for one in &about.collections {
			collections.insert( one.id , fs::read_to_string( text_of( folder , &about , one.id ) )? );
		}
		Ok( Self { about , host , instance , app , collections , folder: folder.to_owned() } )
	}

	/// Where the bytes of an attached file are.
	#[ must_use ]
	pub fn file( &self , id: Uuid ) -> PathBuf {
		attached::folder_of( &self.folder , self.about.instance.id ).join( id.to_string() )
	}

	/// The files of a version of a page or a lambda.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn package( &self , version: Uuid ) -> Result<Vec<u8>> {
		Ok( fs::read( self.folder.join( format!( "versions/{version}.tar" ) ) )? )
	}

	/// Whether what is in it fits together.
	fn check( &self ) -> Result<()> {
		for ( name , database ) in [ ( HOST_FILE , &self.host ) , ( INSTANCE , &self.instance.database ) ] {
			let mut wrong = None;
			database.check_all( |bucket , _| wrong = Some( bucket ) )?;
			ensure!( wrong.is_none() , "a record of {name} does not open" );
		}
		let ( signers , ways ) = self.host.view( |tx| {
			let lists = owner::check_lists( tx )?;
			let mut wrong = None;
			let signers = people::signers(
				tx ,
				&lists ,
				|account| Ok( self.about.owner.person_of( account ) ) ,
				|problem| wrong = Some( problem ) ,
			)?;
			ensure!( wrong.is_none() , "{}" , wrong.unwrap_or_default() );
			let ways = Ways::read( tx )?;
			let of_owner = lists.get( &Whose::Owner ).map_or( &[] as &[ _ ] , Vec::as_slice );
			ways.check( of_owner , &signers )?;
			Ok( ( signers , ways ) )
		})?;
		let known: HashSet<_> =
			self.about.collections.iter().filter( |one| one.has_docs ).map( |one| one.id ).collect();
		for one in &self.about.collections {
			let own = self.instance.collections.by_id( one.id );
			let fits = own.map_or( !one.has_docs , |own| one.has_docs && own.name == one.name );
			ensure!( fits , "the collection {} is not what it says" , one.name );
		}
		self.instance.database.view( |tx| {
			let found = check_all( tx , &self.instance , &signers , &ways )?;
			if let Some( wrong ) = found.wrong.first() {
				bail!( "{wrong}" );
			}
			let of_owner = |account| Ok( self.about.owner.person_of( account ) == Whose::Owner );
			if let Some( wrong ) =
				crate::lists::check_all( tx , self.instance.id , &signers , of_owner )?.wrong.first()
			{
				bail!( "{wrong}" );
			}
			crate::docs::check_places( tx , |collection , account| {
				known.contains( &collection )
					&& ( account == collection || self.about.owner.has_account( account ) )
			})?;
			let ( mut own , mut said ) = ( attached::sizes_of( tx )? , self.about.files() );
			own.sort_unstable();
			said.sort_unstable();
			ensure!( own == said , "its files are not those that it says" );
			Ok( () )
		})
	}
}

fn keys_of( about: &About ) -> Result<HostKeys> {
	Ok( HostKeys::new( Key::from_hex( &about.secret ).context( "its secret is not one" )? ) )
}

/// Where the settings of a collection go. One with docs is a part of the instance.
fn text_of( folder: &Path , about: &About , id: Uuid ) -> PathBuf {
	let has_docs = about.collections.iter().any( |one| one.id == id && one.has_docs );
	if has_docs {
		let own = instance_dir( folder , about.instance.id ).join( "collections" );
		own.join( id.to_string() ).join( "config.yaml" )
	} else {
		folder.join( format!( "collections/{id}.yaml" ) )
	}
}

/// Opens a file with its passphrase into `folder`, which is made for it. It can take `most` bytes.
///
/// # Errors
///
/// If it is not an export, or anything about it is not right. Then nothing of it is left.
pub fn unpack( from: impl Read , phrase: &str , folder: &Path , most: u64 ) -> Result<Stage> {
	let room = Room::new( folder.to_owned() )?;
	let opened = Opened::with_passphrase( from , SealedKind::Export , phrase )
		.context( "this passphrase does not open it, or it is not an export" )?;
	let mut tar = tar::Archive::new( opened );
	let about = {
		let mut entries = tar.entries()?;
		let mut first = next_of( &mut entries , ABOUT , None )?;
		ensure!( first.size() <= LONGEST_ABOUT , "it says too much about itself" );
		let mut text = Vec::new();
		first.read_to_end( &mut text )?;
		drop( first );
		let about: About = serde_json::from_slice( &text ).context( "what it says about itself" )?;
		let files: Vec<_> = about.files().into_iter().map( |( id , _ )| id ).collect();
		let said: Vec<_> = about.parts.iter().map( |( name , _ )| name.clone() ).collect();
		ensure!( about.names( &files ) == said , "it does not have what it says" );
		let once: HashSet<_> = said.iter().collect();
		ensure!( once.len() == said.len() , "it has something twice" );
		let sizes = about.parts.iter().map( |( _ , size )| *size );
		let all = sizes.fold( 0_u64 , u64::saturating_add );
		ensure!( all <= most , "there is not enough room for it on the disk" );
		for ( name , size ) in &about.parts {
			let entry = next_of( &mut entries , name , Some( *size ) )?;
			take( room.path() , &about , name , entry ).with_context( || name.clone() )?;
		}
		ensure!( entries.next().is_none() , "it has more than it says" );
		about
	};
	// What comes after the last entry is a part of the file too, and says whether it is whole.
	io::copy( &mut tar.into_inner() , &mut io::sink() )?;
	let stage = Stage::open( room.path() , about )?;
	stage.check()?;
	room.keep();
	Ok( stage )
}

/// The next thing in the file, which has to be this one.
fn next_of<'a , R: Read>(
	entries: &mut tar::Entries<'a , R> ,
	name: &str ,
	size: Option<u64> ,
) -> Result<tar::Entry<'a , R>> {
	let entry = entries.next().with_context( || format!( "{name} is missing" ) )??;
	let is_it = entry.path_bytes() == name.as_bytes()
		&& entry.header().entry_type() == EntryType::Regular
		&& size.is_none_or( |size| entry.size() == size );
	ensure!( is_it , "there is something else in the place of {name}" );
	Ok( entry )
}

/// Puts one part where it belongs. The names were compared with what they can be.
fn take( folder: &Path , about: &About , name: &str , mut entry: impl Read ) -> Result<()> {
	let keys = keys_of( about )?;
	if name == HOST_FILE {
		return records( &Database::open_host( folder , &keys )? , &HOST_RECORDS , entry );
	}
	if name == INSTANCE {
		let id = about.instance.id;
		let database = Database::open_instance( folder , id , &keys.instance( id ) )?;
		return records( &database , &INSTANCE_RECORDS , entry );
	}
	if let Some( id ) = name.strip_prefix( "files/" ) {
		let path = attached::folder_of( folder , about.instance.id ).join( id );
		return write( &path , &mut entry );
	}
	if let Some( id ) = name.strip_prefix( "versions/" ).and_then( |name| name.strip_suffix( ".tar" ) ) {
		let id: Uuid = id.parse()?;
		let mut packed = Vec::new();
		entry.read_to_end( &mut packed )?;
		for piece in about.pieces.iter().filter( |piece| piece.version == id ) {
			ensure!( version_of( &packed , &piece.defaults ) == id , "it is another version" );
		}
		Code::unpack( &packed )?;
		return write( &folder.join( name ) , &mut &packed[ .. ] );
	}
	let mut text = Vec::new();
	entry.take( LONGEST_TEXT + 1 ).read_to_end( &mut text )?;
	ensure!( text.len() as u64 <= LONGEST_TEXT , "it is too long" );
	let text = String::from_utf8( text )?;
	if name == APP {
		return write( &folder.join( APP ) , &mut text.as_bytes() );
	}
	let id = name.strip_prefix( "collections/" ).and_then( |name| name.strip_suffix( ".yaml" ) );
	let id: Uuid = id.context( "it is unknown" )?.parse()?;
	let own = collections::check( &text ).map( |( name , .. )| name );
	let said = about.collections.iter().find( |one| one.id == id ).map( |one| &one.name );
	ensure!( own.is_ok_and( |own| said == Some( &own ) ) , "these are not its settings" );
	write( &text_of( folder , about , id ) , &mut text.as_bytes() )
}

fn records( database: &Database , allowed: &[ Bucket ] , from: impl Read ) -> Result<()> {
	for ( name , _ ) in import( database , from )? {
		ensure!( allowed.iter().any( |bucket| bucket.name() == name ) , "it has {name}" );
	}
	Ok( () )
}

fn write( path: &Path , from: &mut impl Read ) -> Result<()> {
	private_folder( path.parent().context( "it has no folder" )? )?;
	let mut file = OpenOptions::new().write( true ).create_new( true ).mode( 0o600 ).open( path )?;
	io::copy( from , &mut file )?;
	Ok( file.sync_all()? )
}
