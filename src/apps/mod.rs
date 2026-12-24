//! The apps: which pages each has, who may open them, and what opening one gives.

mod file;
mod open;
mod paths;
mod sites;
#[ cfg( test ) ]
mod tests;

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , PoisonError , RwLock };

use anyhow::{ Context as _ , Result };
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::files::{ write_new , write_over };
use crate::json::Json;
use crate::log;
use crate::people::People;
use crate::pieces::{ Piece , PieceKind , Pieces , Trial };
use crate::store::{ APPS , private_folder };
use crate::wire::Site;
use crate::yaml::Problem;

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
	/// Who has it. A plain address means the first.
	instances: Vec<Uuid> ,
	/// By their paths in the app.
	pages: BTreeMap<String , Uuid> ,
	/// Those the file lists. Its pages can list others.
	lambdas: Vec<Uuid> ,
}

impl App {
	/// Its own address, if it has one.
	fn site( &self ) -> Option<Site> {
		Some( Site { address: self.address.clone()? , app: Some( self.id ) } )
	}
}

/// What `host.db` has of an app. The rest is in the app's own `config.yaml`.
#[ derive( Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Record {
	slug: String ,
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

impl From<Added> for Json {
	fn from( added: Added ) -> Self {
		Self::object( [
			( "name" , added.name.into() ) ,
			( "slug" , added.slug.into() ) ,
			( "address" , added.address.into() ) ,
			( "replaced" , added.replaced.into() ) ,
			( "collections" , added.collections.into() ) ,
		] )
	}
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
		let instances = self.people.instance_names();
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
				let record = Record { slug: app.slug.clone() };
				database.update( |tx| tx.put( APPS , &place , &record ) )?;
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

	fn find( &self , slug: &str ) -> Option<Arc<App>> {
		self.all.read().expect( "nothing panics with this lock" ).get( slug ).cloned()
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
		// Nothing is kept inside the lock, so a panic leaves nothing broken in it.
		let _one_at_a_time = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let instances = self.people.instance_names();
		let mut text = text.to_owned();
		if !file::names_instances( &text ) {
			// Setup makes one, and nothing makes a second one yet.
			let Some( first ) = instances.keys().next() else {
				let message = "the host has no instance yet. Finish setup first".to_owned();
				return Ok( Err( vec![ Problem { line: 0 , message } ] ) );
			};
			if !text.is_empty() && !text.ends_with( '\n' ) {
				text.push( '\n' );
			}
			text += &format!( "instances: [{first}]\n" );
		}
		let known = file::Known {
			pieces: &self.pieces ,
			is_new: true ,
			instances: &instances ,
			main: self.people.address() ,
			addresses: addresses_of( &self.all.read().expect( "nothing panics with this lock" ) ) ,
		};
		let ( mut app , warnings ) = match file::parse( &text , &known ) {
			Ok( parsed ) => parsed ,
			Err( problems ) => return Ok( Err( problems ) ) ,
		};
		for warning in warnings {
			log!( "[apps] warning: {}: {warning}" , app.slug );
		}

		// They come first, so that an app that can be opened has all of them.
		let collections = self.make_collections( &app , &Trial::default() )?;
		let replaced = self.save( &mut app , &text )?;
		let ( name , slug , address ) = ( app.name.clone() , app.slug.clone() , app.address.clone() );
		let id = app.id;
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		all.insert( slug.clone() , Arc::new( app ) );
		drop( all );
		// Nobody can sign in at the old one any more, so nobody is left out here.
		self.people.move_app( id , address.as_deref() )?;
		Ok( Ok( Added { name , slug , address , replaced , collections } ) )
	}

	/// Makes the collections that the app's pages and lambdas list, in each of its
	/// instances. Gives the names of the new ones.
	fn make_collections( &self , app: &App , trial: &Trial ) -> Result<Vec<String>> {
		let mut names = BTreeSet::new();
		let own = app.pages.values().chain( &app.lambdas );
		for piece in own.filter_map( |id| self.pieces.by_id_in( trial , *id ) ) {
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
			let instance = self.people.instance( *id ).context( "an instance is gone" )?;
			for name in &names {
				if instance.collections.find( name ).is_none() {
					// In quotes, because a name such as null is something else.
					let name = Json::from( name.as_str() );
					// It is what it would be without it. Written out, it is easy to change.
					let text = format!( "name: {name}\nnew_docs: {{encryption: end-to-end}}\n" );
					let new = instance.collections.add( &text , &instance.database )?;
					made.push( format!( "{}/{}" , instance.short_name , new.name ) );
				}
			}
		}
		Ok( made )
	}

	/// Writes an app's file, and says whether it took the place of another one. Then the
	/// app gets the ID of that one.
	fn save( &self , app: &mut App , text: &str ) -> Result<bool> {
		let database = self.people.database();
		// Also finds an app that was left out at the start, so that it can be mended.
		let known = database.view( |tx| tx.all::<Record>( APPS ) )?;
		if let Some( ( place , _ ) ) = known.iter().find( |( _ , record )| record.slug == app.slug ) {
			app.id = Uuid::from_slice( place )?;
			write_over( &file_of( &self.folder , app.id ) , text.as_bytes() )?;
			return Ok( true );
		}
		let path = file_of( &self.folder , app.id );
		// The file comes first. If the host stops before host.db knows it, a folder
		// without use is left.
		private_folder( path.parent().context( "it has no folder" )? )?;
		write_new( &path , text.as_bytes() )?;
		let record = Record { slug: app.slug.clone() };
		database.update( |tx| tx.put( APPS , app.id.as_bytes() , &record ) )?;
		Ok( false )
	}
}

/// The slugs of the apps that have an address of their own, by the address.
fn addresses_of( all: &BTreeMap<String , Arc<App>> ) -> BTreeMap<String , String> {
	let own = |app: &Arc<App>| Some( ( app.address.clone()? , app.slug.clone() ) );
	all.values().filter_map( own ).collect()
}

fn file_of( folder: &Path , id: Uuid ) -> PathBuf {
	folder.join( id.to_string() ).join( "config.yaml" )
}

fn lines( problems: &[ Problem ] ) -> String {
	problems.iter().map( Problem::to_string ).collect::<Vec<_>>().join( "; " )
}
