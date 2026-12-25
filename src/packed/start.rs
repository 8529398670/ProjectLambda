//! Brings what is in a pack into the data folder. Every start does it again, so a newer pack takes
//! the place of the one before, and the docs stay.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::path::{ Path , PathBuf };
use std::sync::Arc;

use anyhow::{ Context as _ , Result , bail , ensure };

use super::write::plain;
use super::{ ABOUT , APP , About , package , settings_of };
use crate::apps::{ Apps , Goal };
use crate::encryption::Uuid;
use crate::people::People;
use crate::pieces::{ Code , Package , Pieces , version_of };
use crate::releases::Images;
use crate::store::{ APPS , COLLECTIONS , Database };

/// The one app of this host.
#[ derive( Debug ) ]
pub struct Pack {
	folder: PathBuf ,
	about: About ,
	/// The app's `config.yaml`.
	app: String ,
	/// That of the host.
	config_file: PathBuf ,
}

impl Pack {
	/// `config_file` is that of the host. It has the secrets of the app too.
	///
	/// # Errors
	///
	/// If there is none in the folder, or it is damaged.
	pub fn open( folder: &Path , config_file: &Path ) -> Result<Self> {
		let read = |name: &str| {
			let path = folder.join( name );
			fs::read_to_string( &path ).with_context( || path.display().to_string() )
		};
		let about = serde_json::from_str( &read( ABOUT )? ).context( ABOUT )?;
		let ( folder , config_file ) = ( folder.to_owned() , config_file.to_owned() );
		Ok( Self { about , app: read( APP )? , folder , config_file } )
	}

	pub( crate ) fn config_file( &self ) -> &Path {
		&self.config_file
	}

	/// The ID that the app has on every host.
	pub( crate ) fn id( &self ) -> Uuid {
		self.about.app.id
	}

	pub( crate ) fn has_collection( &self , id: Uuid ) -> bool {
		self.about.collections.iter().any( |one| one.id == id )
	}

	/// Where the app is.
	#[ must_use ]
	pub fn slug( &self ) -> &str {
		&self.about.app.slug
	}

	/// Makes its pages and lambdas live, and nothing else.
	///
	/// # Errors
	///
	/// If the data is that of another app, the pack is damaged, and those of the disk.
	pub fn install( &self , pieces: &Pieces , database: &Database ) -> Result<()> {
		let app = &self.about.app;
		for place in database.view( |tx| tx.places( APPS , &[] , None , usize::MAX ) )? {
			ensure!(
				Uuid::from_slice( &place )? == app.id ,
				"the data folder belongs to another app than {}. Give each its own" ,
				app.name
			);
		}
		let mut live = Vec::new();
		for one in &self.about.pieces {
			let folder = format!( "{}/{}" , one.repo , one.path );
			let read = || -> Result<Package> {
				let packed = fs::read( self.folder.join( package( one.version ) ) )?;
				let defaults = one.defaults.clone();
				ensure!( version_of( &packed , &defaults ) == one.version , "it is damaged" );
				let code = Code::unpack( &packed )?;
				Ok( Package { version: one.version , packed , defaults , code } )
			};
			let read = read().with_context( || format!( "the files of {folder}" ) )?;
			let place = ( &*one.repo , &*one.path , one.kind );
			let ( mut piece , _ ) = pieces.keep( database , place , &one.commit , &read )?;
			piece.image = one.image.as_ref().map( |image| image.id );
			pieces.add_names( database , piece.id , &one.names )?;
			live.push( Arc::new( piece ) );
		}
		pieces.go_live( database , &live )?;
		let live: BTreeSet<_> = live.iter().map( |piece| piece.id ).collect();
		let gone: Vec<_> =
			pieces.all().iter().map( |piece| piece.id ).filter( |id| !live.contains( id ) ).collect();
		pieces.end( database , &gone )
	}

	/// Says which images there are. Their disks are in the pack.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn add_images( &self , images: &Images ) -> Result<()> {
		let all: BTreeMap<_ , _> = self
			.about
			.pieces
			.iter()
			.filter_map( |one| one.image.as_ref() )
			.map( |image| ( image.id , &image.env ) )
			.collect();
		for ( id , env ) in all {
			if images.find( id ).as_ref() != Some( env ) {
				images.add( id , env.clone() )?;
			}
		}
		Ok( () )
	}

	/// Makes the collections that are not there, with the IDs that they had. Without an owner there
	/// is no place for them yet.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn add_collections( &self , people: &People ) -> Result<()> {
		let Some( instance ) = people.instance_names().into_values().next() else { return Ok( () ) };
		let instance = people.instance( instance ).context( "the instance is gone" )?;
		for one in &self.about.collections {
			// One in the trash stays there.
			let known = instance
				.database
				.view( |tx| tx.places( COLLECTIONS , one.id.as_bytes() , None , 1 ) )?;
			if !known.is_empty() || instance.collections.find( &one.name ).is_some() {
				continue;
			}
			let path = self.folder.join( settings_of( one.id ) );
			let text = fs::read_to_string( &path ).with_context( || path.display().to_string() )?;
			instance.collections.add_as( one.id , &text , BTreeMap::new() , &instance.database )?;
		}
		Ok( () )
	}

	/// Adds the app once there is an owner. Its settings are always those of the pack.
	///
	/// # Errors
	///
	/// Those of the disk, and if the settings do not fit.
	pub fn add_app( &self , people: &People , apps: &Apps ) -> Result<()> {
		if people.instance_names().is_empty() {
			return Ok( () );
		}
		self.add_collections( people )?;
		let id = self.about.app.id;
		let here = apps.shown()?.into_iter().find( |one| one.id == id );
		let saved = match &here {
			Some( here ) if plain( &here.text ).is_ok_and( |text| text.trim() == self.app.trim() ) => {
				return Ok( () );
			}
			Some( here ) => apps.save( &self.app , Goal::Change { id , was: &here.text } )? ,
			None => apps.save( &self.app , Goal::As( id ) )? ,
		};
		if let Err( problems ) = saved {
			let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
			bail!( "the app of the pack: {}" , lines.join( "; " ) );
		}
		Ok( () )
	}
}
