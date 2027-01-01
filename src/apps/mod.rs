//! The apps: which pages each has, who may open them, and what opening one gives.

mod file;
mod open;
mod paths;
pub( crate ) mod public;
mod sites;
#[ cfg( test ) ]
mod tests;
mod visits;

use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };
use std::fs;
use std::io;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , PoisonError , RwLock };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::collections::Offline;
use crate::config::edit::{ self , New };
use crate::disk::{ write_new , write_over };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keeping::{ Removed , What };
use crate::log;
use crate::people::{ Instance , People };
use crate::pieces::{ Piece , PieceKind , Pieces , Trial };
use crate::sites::Public;
use crate::store::{ APPS , REMOVED , private_folder };
use crate::wire::{ Access , Failure , Site };
use crate::yaml::Problem;

/// An app that an account may open, and what its pages reach.
pub( crate ) struct Reached {
	pub id: Uuid ,
	pub name: String ,
	pub slug: String ,
	pub collections: BTreeMap<String , Access> ,
	/// The full names of lambdas.
	pub lambdas: BTreeSet<String> ,
}

/// One app, with everything its file names already found.
#[ derive( Debug ) ]
struct App {
	/// Never changes, whatever its file says.
	id: Uuid ,
	name: String ,
	/// No other app has it.
	slug: String ,
	/// Its own address, if it has one. Then it is only there.
	address: Option<String> ,
	icon: Option<String> ,
	color: Option<String> ,
	description: Option<String> ,
	/// Whether the home screen shows it.
	listed: bool ,
	/// Other links that the home screen shows with it, each with its name.
	links: Vec<( String , String )> ,
	/// What can be done in it while the host is away, if nothing else is stricter.
	offline: Offline ,
	/// Who has it. One that was removed can come back, so it stays in here.
	instances: Vec<Uuid> ,
	/// By their paths in the app.
	pages: BTreeMap<String , Uuid> ,
	/// Those the file lists. Its pages can list others.
	lambdas: Vec<Uuid> ,
	/// By their names.
	clients: BTreeMap<String , Client> ,
	/// The public sites that its file has, by their names.
	sites: BTreeMap<String , Public> ,
}

/// A part of an app that runs elsewhere.
#[ derive( Debug ) ]
struct Client {
	/// Where it can run.
	origins: Vec<String> ,
	collections: BTreeMap<String , Access> ,
	lambdas: Vec<Uuid> ,
}

impl App {
	/// Its pages and lambdas, with those that only a client uses.
	fn pieces( &self ) -> impl Iterator<Item = &Uuid> {
		let of_clients = self.clients.values().flat_map( |client| &client.lambdas );
		self.pages.values().chain( &self.lambdas ).chain( of_clients )
	}

	/// Its own address, if it has one.
	fn site( &self ) -> Option<Site> {
		Some( Site { address: self.address.clone()? , app: Some( self.id ) } )
	}
}

/// What `host.db` has of an app. The rest is in the app's own `config.yaml`.
#[ derive( Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Record {
	slug: String ,
	/// The public sites as the owner allowed them, by their names. Whatever the file says now, these
	/// count until the owner allows something else.
	#[ serde( default , skip_serializing_if = "BTreeMap::is_empty" ) ]
	sites: BTreeMap<String , Public> ,
}

/// Every app of the host.
pub struct Apps {
	people: Arc<People> ,
	pieces: Arc<Pieces> ,
	/// Has one folder for each app.
	folder: PathBuf ,
	/// By their slugs.
	all: RwLock<BTreeMap<String , Arc<App>>> ,
	/// Lets one app be added at a time. It has why others are left out.
	adding: Mutex<BTreeMap<Uuid , String>> ,
}

/// What `host add-app` did.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct Added {
	pub name: String ,
	pub slug: String ,
	/// Its own address, if it has one.
	pub address: Option<String> ,
	/// Whether there was an app with this slug.
	pub replaced: bool ,
	/// The collections it made, each with the short name of its instance in front,
	/// such as `home/cards`.
	pub collections: Vec<String> ,
}

/// Which app a text is for.
#[ derive( Clone , Copy , Debug ) ]
pub enum Goal<'a> {
	/// The one with the same slug, or a new one.
	Slug ,
	/// A new one. It is wrong if there is one with this slug.
	New ,
	/// The same, with this UUID if no other app has or had it.
	As( Uuid ) ,
	/// This one, if its text is still what it was when the change began.
	Change { id: Uuid , was: &'a str } ,
}

/// What belongs to an app, for an export.
#[ derive( Debug ) ]
pub struct Contents {
	pub id: Uuid ,
	pub slug: String ,
	pub name: String ,
	/// Its `config.yaml`.
	pub text: String ,
	/// The one whose data it is about.
	pub instance: Uuid ,
	/// Its pages and lambdas, with every lambda that these list.
	pub pieces: BTreeSet<Uuid> ,
	/// The names of the collections and the secrets that these list.
	pub collections: BTreeSet<String> ,
	pub secrets: BTreeSet<String> ,
}

/// One app as the owner sees it.
#[ derive( Debug ) ]
pub struct Shown {
	pub id: Uuid ,
	/// The slug, if it is left out.
	pub name: String ,
	pub slug: String ,
	/// Its `config.yaml`.
	pub text: String ,
	/// Why nobody can open it, if so.
	pub problem: Option<String> ,
	/// Whether there is a version before this one.
	pub has_before: bool ,
}

impl From<Added> for Json {
	fn from( added: Added ) -> Self {
		Self::object( [
			( "name" , added.name.into() ) ,
			( "slug" , added.slug.into() ) ,
			( "address" , added.address.into() ) ,
			( "replaced" , added.replaced.into() ) ,
			( "collections" , added.collections.into() ) ,
		])
	}
}

/// How many parts of a link can be the ID of a doc.
const MOST_PARTS: usize = 20;

/// What a link leads to.
pub( crate ) struct Target {
	pub app: Uuid ,
	/// Those that its page lists.
	pub collections: Vec<String> ,
	/// What can be the ID of a doc.
	pub parts: Vec<String> ,
}

impl Apps {
	/// Reads every app.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn open( data_dir: &Path , people: Arc<People> , pieces: Arc<Pieces> ) -> Result<Self> {
		let folder = data_dir.join( "apps" );
		let ( all , adding ) = ( RwLock::default() , Mutex::default() );
		let apps = Self { people , pieces , folder , all , adding };
		apps.read_missing()?;
		Ok( apps )
	}

	/// Reads the apps that are not there yet. One that cannot be opened, such as when a page of
	/// it is not live, is named in the log and stops nothing else. It is read again once
	/// something new is live.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the list.
	pub fn read_missing( &self ) -> Result<()> {
		let mut left_out = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let instances = self.people.known_names();
		let database = self.people.database();
		let known: BTreeSet<_> = self.list().iter().map( |app| app.id ).collect();
		for ( place , record ) in database.view( |tx| tx.all::<Record>( APPS ) )? {
			let id = Uuid::from_slice( &place )?;
			if known.contains( &id ) {
				continue;
			}
			let path = file_of( &self.folder , id );
			let mut app = match self.read( &path , &instances ) {
				Ok( app ) => app ,
				Err( reason ) => {
					if left_out.insert( id , reason.clone() ).as_ref() != Some( &reason ) {
						log!( "[apps] {} is left out: {reason}" , path.display() );
					}
					continue;
				}
			};
			app.id = id;
			// The file can have been changed while the host was off.
			self.people.move_app( id , app.address.as_deref() )?;
			if record.slug != app.slug {
				let rename = |one: &mut Record| one.slug.clone_from( &app.slug );
				database.update( |tx| tx.change( APPS , &place , rename ) )?;
			}
			self.make_collections( &app , &Trial::default() )?;
			if left_out.remove( &id ).is_some() {
				log!( "[apps] {} is there now" , app.slug );
			}
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			all.insert( app.slug.clone() , Arc::new( app ) );
		}
		Ok( () )
	}

	/// Reads the file of an app that is not in the list.
	fn read( &self , path: &Path , instances: &BTreeMap<String , Uuid> ) -> Result<App , String> {
		let text = fs::read_to_string( path ).map_err( |error| error.to_string() )?;
		let all = self.all.read().expect( "nothing panics with this lock" );
		let known = file::Known {
			pieces: &self.pieces ,
			is_new: false ,
			instances ,
			main: self.people.address() ,
			addresses: addresses_of( &all ) ,
			sites: sites_of( &all ) ,
		};
		let ( app , _ ) = file::parse( &text , &known ).map_err( |problems| lines( &problems ) )?;
		if all.contains_key( &app.slug ) {
			return Err( format!( "another app has the slug {}" , app.slug ) );
		}
		Ok( app )
	}

	/// Every page and lambda there is.
	#[ must_use ]
	pub fn pieces( &self ) -> &Arc<Pieces> {
		&self.pieces
	}

	/// Reads one version of a page or a lambda, which does not have to be live.
	///
	/// # Errors
	///
	/// If the host has not kept it.
	pub fn load( &self , piece: Uuid , version: Uuid ) -> Result<Piece> {
		self.pieces.load( self.people.database() , piece , version )
	}

	/// Makes the collections that the apps will need once these versions are live.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn prepare( &self , trial: &Trial ) -> Result<()> {
		let _one_at_a_time = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		for app in self.list() {
			for made in self.make_collections( &app , trial )? {
				log!( "[apps] {} has the new collection {made}" , app.slug );
			}
		}
		Ok( () )
	}

	/// What a link leads to in an instance, read like the shell reads an address. There is nothing if
	/// it leads elsewhere.
	pub( crate ) fn target_of( &self , link: &str , instance: &Instance ) -> Option<Target> {
		let link = link.trim();
		let ( link , after ) = link.split_at( link.find( [ '?' , '#' ] ).unwrap_or( link.len() ) );
		let own = self.list().into_iter().find_map( |app| {
			let rest = link.strip_prefix( app.address.as_deref()? )?;
			( rest.is_empty() || rest.starts_with( '/' ) ).then( || ( app , rest.to_owned() ) )
		});
		let ( app , path , is_at_app ) = match own {
			Some( ( app , rest ) ) => ( Some( app ) , rest , true ) ,
			None => {
				let path = link.strip_prefix( self.people.address() ).unwrap_or( link ).to_owned();
				( None , path , false )
			}
		};
		let path = if path.is_empty() { "/" } else { &path };
		let ( app , address ) = if is_at_app {
			( app? , paths::read_at_app( path )? )
		} else {
			let ( slug , address ) = paths::read( path )?;
			( self.find( slug )? , address )
		};
		let is_here = app.instances.contains( &instance.id )
			&& address.instance.is_none_or( |name| instance.answers_to( name ) );
		let ( _ , page , view ) = paths::find( &app.pages , address.rest ).filter( |_| is_here )?;
		let page = self.pieces().by_id( *page )?;
		// Pages put the ID of a doc in the path or behind it.
		let parts = view.split( '/' ).chain( after.split( [ '?' , '#' , '&' , '=' , '/' ] ) );
		let parts = parts.filter( |part| !part.is_empty() ).take( MOST_PARTS ).map( str::to_owned );
		Some( Target {
			app: app.id ,
			collections: page.collections.keys().cloned().collect() ,
			parts: parts.collect() ,
		})
	}

	fn find( &self , slug: &str ) -> Option<Arc<App>> {
		self.all.read().expect( "nothing panics with this lock" ).get( slug ).cloned()
	}

	/// Finds everything that belongs to an app, in one of its instances or else in the first.
	///
	/// # Errors
	///
	/// If a lambda of it is not live, and those of the disk.
	pub fn contents( &self , slug: &str , instance: Option<Uuid> ) -> Result<Option<Contents>> {
		let Some( app ) = self.find( slug ) else { return Ok( None ) };
		let mut all = self.instances_of( &app );
		let instance = all.find( |one| instance.is_none_or( |instance| instance == one.id ) );
		let mut contents = Contents {
			id: app.id ,
			slug: app.slug.clone() ,
			name: app.name.clone() ,
			text: fs::read_to_string( file_of( &self.folder , app.id ) )? ,
			instance: instance.context( "the app is in no such instance" )?.id ,
			pieces: BTreeSet::new() ,
			collections: BTreeSet::new() ,
			secrets: BTreeSet::new() ,
		};
		let mut left: Vec<_> = app.pieces().copied().collect();
		let of_clients = app.clients.values().flat_map( |client| client.collections.keys() );
		contents.collections.extend( of_clients.cloned() );
		while let Some( id ) = left.pop() {
			if !contents.pieces.insert( id ) {
				continue;
			}
			let piece = self.pieces.by_id( id ).context( "a page or a lambda of it is not live" )?;
			contents.collections.extend( piece.collections.keys().cloned() );
			contents.secrets.extend( piece.secrets.iter().cloned() );
			for name in piece.lambdas.iter().chain( &piece.undo ) {
				let found = self.pieces.find( name , PieceKind::Lambda );
				left.push( found.map_err( anyhow::Error::msg )?.id );
			}
		}
		Ok( Some( contents ) )
	}

	/// The instances that have an app now, in the order of its file.
	fn instances_of( &self , app: &App ) -> impl Iterator<Item = Arc<Instance>> {
		app.instances.iter().filter_map( |id| self.people.instance( *id ) )
	}

	/// How far behind an instance is in the list of an app. Plain links lead to the first one.
	pub( crate ) fn place_in( &self , app: Uuid , instance: Uuid ) -> usize {
		let found = self.list().into_iter().find( |one| one.id == app );
		let place = found.and_then( |app| app.instances.iter().position( |id| *id == instance ) );
		place.unwrap_or( usize::MAX )
	}

	/// The pages and lambdas that no app has, also not through another one, and the collections that
	/// nothing in an app of their instance lists. Each comes with its name and what it is.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn in_no_app( &self ) -> Vec<( Uuid , String , &'static str , Option<Uuid> )> {
		let all = self.pieces.all();
		let by_name: HashMap<_ , _> = all.iter().map( |one| ( one.name.as_str() , one ) ).collect();
		let ( mut everywhere , mut listed ) = ( HashSet::new() , HashSet::new() );
		for app in self.list() {
			let clients = app.clients.values().flat_map( |one| &one.lambdas );
			let sites = app.sites.values().flat_map( |one| &one.published_by );
			let own = app.pages.values().chain( &app.lambdas ).chain( clients ).chain( sites );
			let ( mut next , mut has ) = ( own.copied().collect::<Vec<_>>() , HashSet::new() );
			while let Some( id ) = next.pop() {
				if !has.insert( id ) {
					continue;
				}
				let Some( piece ) = all.iter().find( |one| one.id == id ) else { continue };
				let named = piece.lambdas.iter().filter_map( |name| by_name.get( name.as_str() ) );
				next.extend( named.map( |one| one.id ) );
				for instance in &app.instances {
					listed.extend(
						piece.collections.keys().map( |name| ( *instance , name.clone() ) ) ,
					);
				}
			}
			for name in app.clients.values().flat_map( |one| one.collections.keys() ) {
				listed.extend( app.instances.iter().map( |instance| ( *instance , name.clone() ) ) );
			}
			everywhere.extend( has );
		}
		let mut found = Vec::new();
		for piece in all.iter().filter( |one| !everywhere.contains( &one.id ) ) {
			found.push( ( piece.id , piece.name.clone() , piece.kind.as_str() , None ) );
		}
		for instance in self.people.instances().into_iter().filter( |one| !one.is_test ) {
			for one in instance.collections.all() {
				if !listed.contains( &( instance.id , one.name.clone() ) ) {
					found.push( ( one.id , one.name.clone() , "collection" , Some( instance.id ) ) );
				}
			}
		}
		found
	}

	/// The apps that an instance has, and whether each is in another one too.
	#[ must_use ]
	pub fn in_instance( &self , instance: Uuid ) -> Vec<( Uuid , String , bool )> {
		let all = self.list().into_iter().filter( |app| app.instances.contains( &instance ) );
		let is_elsewhere = |app: &App| self.instances_of( app ).any( |other| other.id != instance );
		all.map( |app| ( app.id , app.name.clone() , is_elsewhere( &app ) ) ).collect()
	}

	/// Adds an instance at the end of an app's list, or takes it out if it is not the only one.
	/// The inner error says what is wrong.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_found`.
	pub fn change_instances(
		&self ,
		id: Uuid ,
		instance: &Instance ,
		is_in: bool ,
	) -> Result<Result<() , String>> {
		let app = self.by_id( id ).ok_or_else( no_app )?;
		let mut all = app.instances.clone();
		all.retain( |one| *one != instance.id );
		if is_in {
			all.push( instance.id );
		}
		if all == app.instances || all.is_empty() {
			return Ok( Ok( () ) );
		}
		let every = self.people.instances();
		let names = all.iter().filter_map( |id| every.iter().find( |one| one.id == *id ) );
		let names = New::List( names.map( |one| New::Text( one.short_name() ) ).collect() );
		let text = fs::read_to_string( file_of( &self.folder , id ) )?;
		let new = edit::change( &text , &[ "instances" ] , Some( &names ) )?;
		let saved = self.save( &new , Goal::Change { id , was: &text } )?;
		Ok( saved.map( |_| () ).map_err( |problems| lines( &problems ) ) )
	}

	/// All apps, by slug.
	fn list( &self ) -> Vec<Arc<App>> {
		self.all.read().expect( "nothing panics with this lock" ).values().cloned().collect()
	}

	/// Adds an app from the text of its `config.yaml`, or replaces the one with the
	/// same slug, and makes the collections that it needs and are not there. If the
	/// file names no instance, the app is for the host's first one, and that is
	/// written into it.
	///
	/// The inner error has everything that is wrong in the file. Then nothing was
	/// changed.
	///
	/// # Errors
	///
	/// Those of the disk. Adding the app again carries on where it stopped.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the list.
	pub fn add( &self , text: &str ) -> Result<Result<Added , Vec<Problem>>> {
		self.save( text , Goal::Slug )
	}

	/// Reads the text of an app and changes nothing. It gives the warnings.
	///
	/// # Errors
	///
	/// With what is wrong with it.
	///
	/// # Panics
	///
	/// As `add`.
	pub fn look( &self , text: &str , own: Option<Uuid> ) -> Result<Vec<Problem> , Vec<Problem>> {
		self.parse( text , own ).map( |( _ , warnings )| warnings )
	}

	/// `own` is the app that the text is for, if there is one already.
	fn parse( &self , text: &str , own: Option<Uuid> ) -> Result<( App , Vec<Problem> ) , Vec<Problem>> {
		let mut others = self.all.read().expect( "nothing panics with this lock" ).clone();
		others.retain( |_ , app| Some( app.id ) != own );
		let known = file::Known {
			pieces: &self.pieces ,
			is_new: own.is_none() ,
			instances: &self.people.known_names() ,
			main: self.people.address() ,
			addresses: addresses_of( &others ) ,
			sites: sites_of( &others ) ,
		};
		file::parse( text , &known )
	}

	/// Every app there is, also those that are left out.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn shown( &self ) -> Result<Vec<Shown>> {
		let left_out = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let mut shown = Vec::new();
		for ( place , record ) in self.people.database().view( |tx| tx.all::<Record>( APPS ) )? {
			let id = Uuid::from_slice( &place )?;
			let path = file_of( &self.folder , id );
			let text = match fs::read_to_string( &path ) {
				Err( error ) if error.kind() != io::ErrorKind::NotFound => {
					return Err( error ).with_context( || path.display().to_string() );
				}
				// Without its file it is one of those that are left out.
				found => found.unwrap_or_default() ,
			};
			let ( problem , has_before ) = ( left_out.get( &id ).cloned() , before( &path ).exists() );
			let slug = record.slug;
			let name = self.by_id( id ).map_or_else( || slug.clone() , |app| app.name.clone() );
			shown.push( Shown { id , name , slug , text , problem , has_before } );
		}
		shown.sort_by( |one , other| one.slug.cmp( &other.slug ) );
		Ok( shown )
	}

	fn by_id( &self , id: Uuid ) -> Option<Arc<App>> {
		self.list().into_iter().find( |app| app.id == id )
	}

	/// What an app is called.
	pub( crate ) fn name_of( &self , id: Uuid ) -> Option<String> {
		self.by_id( id ).map( |app| app.name.clone() )
	}

	/// The names of the collections that an app's pages and lambdas use.
	pub( crate ) fn collections_of( &self , id: Uuid ) -> BTreeSet<String> {
		let Some( app ) = self.by_id( id ) else { return BTreeSet::new() };
		let all = app.pages.values().chain( &app.lambdas );
		let all = all.filter_map( |id| self.pieces.by_id( *id ) );
		all.flat_map( |one| one.collections.keys().map( ToString::to_string ).collect::<Vec<_>>() )
			.collect()
	}

	/// The names of the apps that have one of these pages, or a lambda of theirs, by its UUID.
	#[ must_use ]
	pub fn using( &self ) -> BTreeMap<Uuid , BTreeSet<String>> {
		let mut using = BTreeMap::<Uuid , BTreeSet<String>>::new();
		for app in self.list() {
			for id in app.pages.values().chain( &app.lambdas ) {
				using.entry( *id ).or_default().insert( app.name.clone() );
				let lambdas = self.pieces.by_id( *id ).map( |piece| piece.lambdas.clone() );
				for lambda in
					lambdas.iter().flatten().filter_map( |name| self.pieces.id_of( name ) )
				{
					using.entry( lambda ).or_default().insert( app.name.clone() );
				}
			}
		}
		using
	}

	/// The instances in which apps use each page and lambda.
	#[ must_use ]
	pub fn places( &self ) -> BTreeMap<Uuid , BTreeSet<Uuid>> {
		let mut places = BTreeMap::<Uuid , BTreeSet<Uuid>>::new();
		for app in self.list() {
			for id in app.pages.values().chain( &app.lambdas ) {
				places.entry( *id ).or_default().extend( &app.instances );
				let lambdas = self.pieces.by_id( *id ).map( |piece| piece.lambdas.clone() );
				for lambda in
					lambdas.iter().flatten().filter_map( |name| self.pieces.id_of( name ) )
				{
					places.entry( lambda ).or_default().extend( &app.instances );
				}
			}
		}
		places
	}

	/// Brings back the file from before the last change. The one of now is then the one before.
	///
	/// # Errors
	///
	/// Those of `save`, and `not_found`.
	pub fn go_back( &self , id: Uuid , was: &str ) -> Result<Result<Added , Vec<Problem>>> {
		let old = before( &file_of( &self.folder , id ) );
		if !old.exists() {
			return Err( Failure::not_found( "There is no version before this one." ).into() );
		}
		self.save( &fs::read_to_string( &old )? , Goal::Change { id , was } )
	}

	/// Takes an app away. It can come back. What its pages have saved stays, because another app
	/// may use it.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_found`.
	///
	/// # Panics
	///
	/// As `add`.
	pub fn remove( &self , id: Uuid , now: Timestamp ) -> Result<()> {
		let mut left_out = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let name = self.by_id( id ).map( |app| app.name.clone() );
		self.people.database().update( |tx| {
			let record: Option<Record> = tx.get( APPS , id.as_bytes() )?;
			let Record { slug , .. } = record.ok_or_else( no_app )?;
			tx.delete( APPS , id.as_bytes() )?;
			let what = What::App { slug: slug.clone() };
			Removed { name: name.unwrap_or( slug ) , at: now , what }.put( tx , id )
		})?;
		left_out.remove( &id );
		self.all.write().expect( "nothing panics with this lock" ).retain( |_ , app| app.id != id );
		self.people.move_app( id , None )
	}

	/// Brings a removed app back. The inner error says why it cannot.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn bring_back( &self , id: Uuid , slug: &str ) -> Result<Result<() , String>> {
		let one_at_a_time = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let text = fs::read_to_string( file_of( &self.folder , id ) )?;
		if let Err( problems ) = self.parse( &text , Some( id ) ) {
			return Ok( Err( lines( &problems ) ) );
		}
		let database = self.people.database();
		let all = database.view( |tx| tx.all::<Record>( APPS ) )?;
		if all.iter().any( |( _ , record )| record.slug == slug ) {
			return Ok( Err( format!( "another app has the slug {slug}" ) ) );
		}
		database.update( |tx| {
			tx.put(
				APPS ,
				id.as_bytes() ,
				&Record { slug: slug.to_owned() , sites: BTreeMap::new() } ,
			)?;
			tx.delete( REMOVED , id.as_bytes() )
		})?;
		drop( one_at_a_time );
		self.read_missing().map( Ok )
	}

	/// Deletes a removed app for good.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn purge( &self , id: Uuid ) -> Result<()> {
		self.people.database().update( |tx| {
			crate::sites::forget_app( tx , id )?;
			tx.delete( REMOVED , id.as_bytes() )
		})?;
		if let Err( error ) = fs::remove_dir_all( self.folder.join( id.to_string() ) ) {
			log!( "[error] the folder of an app that is gone is still there: {error}" );
		}
		Ok( () )
	}

	/// Checks the text of an app and saves it. What is wrong with it is in the inner error.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_found` or `changed` for an app that is not as it was.
	///
	/// # Panics
	///
	/// As `add`.
	pub fn save( &self , text: &str , goal: Goal<'_> ) -> Result<Result<Added , Vec<Problem>>> {
		// Nothing is kept inside the lock, so a panic leaves nothing broken in it.
		let mut left_out = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		if let Goal::Change { id , was } = goal {
			let known =
				self.people.database().view( |tx| tx.get::<Record>( APPS , id.as_bytes() ) )?;
			known.ok_or_else( no_app )?;
			if fs::read_to_string( file_of( &self.folder , id ) ).unwrap_or_default() != was {
				return Err( Failure::changed( None ).into() );
			}
		}
		let instances = self.people.instance_names();
		let mut text = text.to_owned();
		if !file::names_instances( &text ) {
			let mut names = instances.keys();
			let first = match ( names.next() , names.next() ) {
				( Some( first ) , None ) => first ,
				( None , _ ) => {
					let message =
						"the host has no instance yet. Finish setup first".to_owned();
					return Ok( Err( vec![ Problem { line: 0 , message } ] ) );
				}
				// Nobody but the owner knows who should have it.
				( Some( _ ) , Some( _ ) ) => {
					let names: Vec<_> = instances.keys().cloned().collect();
					let message =
						format!( "instances must name at least one of {}" , names.join( ", " ) );
					return Ok( Err( vec![ Problem { line: 0 , message } ] ) );
				}
			};
			if !text.is_empty() && !text.ends_with( '\n' ) {
				text.push( '\n' );
			}
			text += &format!( "instances: [{first}]\n" );
		}
		let own = if let Goal::Change { id , .. } = goal { Some( id ) } else { None };
		let ( mut app , warnings ) = match self.parse( &text , own ) {
			Ok( parsed ) => parsed ,
			Err( problems ) => return Ok( Err( problems ) ) ,
		};
		for warning in warnings {
			log!( "[apps] warning: {}: {warning}" , app.slug );
		}

		if let Goal::As( id ) = goal {
			let is_known = |bucket| {
				self.people
					.database()
					.view( |tx| Ok( !tx.places( bucket , id.as_bytes() , None , 1 )?.is_empty() ) )
			};
			if !is_known( APPS )? && !is_known( REMOVED )? {
				app.id = id;
			}
		}

		// They come first, so that an app that can be opened has all of them.
		let place = match self.place_for( &app , goal )? {
			Ok( place ) => place ,
			Err( message ) => return Ok( Err( vec![ Problem { line: 0 , message } ] ) ) ,
		};
		let collections = self.make_collections( &app , &Trial::default() )?;
		let replaced = self.write( &mut app , place , &text )?;
		let ( name , slug , address ) = ( app.name.clone() , app.slug.clone() , app.address.clone() );
		let id = app.id;
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		// It can have another slug now.
		all.retain( |_ , other| other.id != id );
		all.insert( slug.clone() , Arc::new( app ) );
		drop( all );
		left_out.remove( &id );
		// Nobody can sign in at the old one any more, so nobody is left out here.
		self.people.move_app( id , address.as_deref() )?;
		Ok( Ok( Added { name , slug , address , replaced , collections } ) )
	}

	/// Makes the collections that the app's pages and lambdas list, in each of its
	/// instances. Gives the names of the new ones.
	fn make_collections( &self , app: &App , trial: &Trial ) -> Result<Vec<String>> {
		let of_clients = app.clients.values().flat_map( |client| client.collections.keys() );
		let mut names: BTreeSet<_> = of_clients.cloned().collect();
		for piece in app.pieces().filter_map( |id| self.pieces.by_id_in( trial , *id ) ) {
			names.extend( piece.collections.keys().cloned() );
			if piece.kind == PieceKind::Page {
				for lambda in &piece.lambdas {
					let found = self.pieces.find_in( Some( trial ) , lambda , PieceKind::Lambda );
					names.extend(
						found.iter().flat_map( |lambda| lambda.collections.keys().cloned() ) ,
					);
				}
			}
		}
		let mut made = Vec::new();
		for id in &app.instances {
			// One that was removed gets them when it comes back.
			let Some( instance ) = self.people.instance( *id ) else { continue };
			for name in &names {
				if instance.collections.find( name ).is_none() {
					// In quotes, because a name such as null is something else.
					let name = Json::from( name.as_str() );
					// It is what it would be without it. Written out, it is easy to change.
					let text = format!( "name: {name}\nnew_docs: {{encryption: end-to-end}}\n" );
					let new = instance.collections.add( &text , &instance.database )?;
					made.push( format!( "{}/{}" , instance.short_name() , new.name ) );
				}
			}
		}
		Ok( made )
	}

	/// Finds the app that a text replaces, if it does. The inner error says why it cannot.
	fn place_for( &self , app: &App , goal: Goal<'_> ) -> Result<Result<Option<Uuid> , String>> {
		let database = self.people.database();
		// Also finds an app that was left out at the start, so that it can be mended.
		let known = database.view( |tx| tx.all::<Record>( APPS ) )?;
		let taken = known.iter().find( |( _ , record )| record.slug == app.slug );
		let taken = taken.map( |( place , _ )| Uuid::from_slice( place ) ).transpose()?;
		let is_free = |own: Option<Uuid>| taken.is_none() || taken == own;
		Ok( match goal {
			Goal::Slug => Ok( taken ) ,
			Goal::New | Goal::As( _ ) if is_free( None ) => Ok( None ) ,
			Goal::Change { id , .. } if is_free( Some( id ) ) => Ok( Some( id ) ) ,
			_ => Err( format!( "another app has the slug {}" , app.slug ) ) ,
		})
	}

	/// Writes the file and the record of an app. It says whether there was one before.
	fn write( &self , app: &mut App , place: Option<Uuid> , text: &str ) -> Result<bool> {
		let database = self.people.database();
		if let Some( id ) = place {
			app.id = id;
			let path = file_of( &self.folder , id );
			if let Ok( old ) = fs::read( &path )
				&& old != text.as_bytes()
			{
				write_over( &before( &path ) , &old )?;
			}
			write_over( &path , text.as_bytes() )?;
			database.update( |tx| {
				let old: Option<Record> = tx.get( APPS , id.as_bytes() )?;
				// One that the file leaves out needs a new yes when it comes back.
				let mut sites = old.map( |old| old.sites ).unwrap_or_default();
				sites.retain( |name , _| app.sites.contains_key( name ) );
				tx.put( APPS , id.as_bytes() , &Record { slug: app.slug.clone() , sites } )
			})?;
			return Ok( true );
		}
		let path = file_of( &self.folder , app.id );
		// The file comes first. If the host stops before host.db knows it, a folder
		// without use is left.
		private_folder( path.parent().context( "it has no folder" )? )?;
		write_new( &path , text.as_bytes() )?;
		let record = Record { slug: app.slug.clone() , sites: BTreeMap::new() };
		database.update( |tx| tx.put( APPS , app.id.as_bytes() , &record ) )?;
		Ok( false )
	}
}

/// The file of an app from before its last change, beside the one of now.
fn before( file: &Path ) -> PathBuf {
	file.with_extension( "yaml.before" )
}

fn no_app() -> Failure {
	Failure::not_found( "There is no such app." )
}

/// The slugs of the apps that have an address of their own, by the address.
fn addresses_of( all: &BTreeMap<String , Arc<App>> ) -> BTreeMap<String , String> {
	let own = |app: &Arc<App>| Some( ( app.address.clone()? , app.slug.clone() ) );
	all.values().filter_map( own ).collect()
}

/// The same of their public sites.
fn sites_of( all: &BTreeMap<String , Arc<App>> ) -> BTreeMap<String , String> {
	let own = |app: &Arc<App>| {
		app.sites
			.values()
			.map( |site| ( site.address.clone() , app.slug.clone() ) )
			.collect::<Vec<_>>()
	};
	all.values().flat_map( own ).collect()
}

/// Takes an instance out of the files of all apps, before it is deleted for good while the host is
/// off. An app that nobody else has goes into the trash, as it does while the host runs.
pub( crate ) fn leave(
	people: &People ,
	data_dir: &Path ,
	gone: &Instance ,
	now: Timestamp ,
) -> Result<()> {
	let folder = data_dir.join( "apps" );
	for ( place , Record { slug , .. } ) in people.database().view( |tx| tx.all::<Record>( APPS ) )? {
		let id = Uuid::from_slice( &place )?;
		let path = file_of( &folder , id );
		let text = match fs::read_to_string( &path ) {
			Ok( text ) => text ,
			// The host says at its start that it leaves such an app out, and the rest is restored.
			Err( error ) => {
				log!( "[error] the file of the app {slug}, {}: {error}" , path.display() );
				continue;
			}
		};
		let mut left = file::list_of_instances( &text );
		let before = left.len();
		left.retain( |name| !gone.answers_to( name ) );
		if left.len() == before {
			continue;
		}
		if left.is_empty() {
			people.database().update( |tx| {
				tx.delete( APPS , &place )?;
				let what = What::App { slug: slug.clone() };
				Removed { name: slug , at: now , what }.put( tx , id )
			})?;
			continue;
		}
		let left = New::List( left.into_iter().map( New::Text ).collect() );
		write_over( &path , edit::change( &text , &[ "instances" ] , Some( &left ) )?.as_bytes() )?;
	}
	Ok( () )
}

fn file_of( folder: &Path , id: Uuid ) -> PathBuf {
	folder.join( id.to_string() ).join( "config.yaml" )
}

fn lines( problems: &[ Problem ] ) -> String {
	problems.iter().map( Problem::to_string ).collect::<Vec<_>>().join( "; " )
}
