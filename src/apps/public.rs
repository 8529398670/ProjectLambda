//! The public sites that apps have, as their files and the owner say. What is on them is in
//! `crate::sites`.

use anyhow::Result;

use super::{ Apps , Record };
use crate::encryption::Uuid;
use crate::sites::{ OfApp , Public };
use crate::store::APPS;

impl Apps {
	/// Every site that an app's file has.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn public_sites( &self ) -> Result<Vec<OfApp>> {
		let records = self.people.database().view( |tx| tx.all::<Record>( APPS ) )?;
		let mut found = Vec::new();
		for ( place , mut record ) in records {
			let Some( app ) = self.by_id( Uuid::from_slice( &place )? ) else { continue };
			for ( name , site ) in &app.sites {
				found.push( OfApp {
					app: app.id ,
					app_name: app.name.clone() ,
					name: name.clone() ,
					in_file: site.clone() ,
					allowed: record.sites.remove( name ) ,
				});
			}
		}
		Ok( found )
	}

	/// The sites of one app that count now, by what may publish there.
	pub( crate ) fn public_sites_of( &self , app: Uuid ) -> Result<Vec<OfApp>> {
		// Most apps have none, and then nothing is read.
		if self.by_id( app ).is_none_or( |app| app.sites.is_empty() ) {
			return Ok( Vec::new() );
		}
		Ok( self.public_sites()?.into_iter().filter( |one| one.app == app ).collect() )
	}

	/// Has a site count as the owner saw it. It is not done if the file says something else now.
	pub( crate ) fn allow_site( &self , app: Uuid , name: &str , seen: &str ) -> Result<bool> {
		let Some( found ) = self.by_id( app ) else { return Ok( false ) };
		let now = found.sites.get( name ).filter( |site| site.sum() == seen );
		let Some( now ) = now else { return Ok( false ) };
		self.people.database().update( |tx| {
			let Some( mut record ) = tx.get::<Record>( APPS , app.as_bytes() )? else {
				return Ok( false );
			};
			// Those that the file does not have any more would count again if it had them back.
			record.sites.retain( |name , _| found.sites.contains_key( name ) );
			record.sites.insert( name.to_owned() , Public::clone( now ) );
			tx.put( APPS , app.as_bytes() , &record )?;
			Ok( true )
		})
	}
}
