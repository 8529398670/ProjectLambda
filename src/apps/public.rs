//! The public sites that apps have, as their files and the owner say. What is on them is in
//! `crate::sites`.

use std::sync::PoisonError;

use anyhow::Result;

use super::{ Apps , Record };
use crate::backup::standing::Marks;
use crate::encryption::Uuid;
use crate::sites::{ OfApp , Public };
use crate::store::{ APPS , Tx , WriteTx };
use crate::wire::Failure;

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
		// Neither the files of the apps nor another yes changes from here on.
		let _one_at_a_time = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
		let Some( found ) = self.by_id( app ) else { return Ok( false ) };
		let now = found.sites.get( name ).filter( |site| site.sum() == seen );
		let Some( now ) = now else { return Ok( false ) };
		let is_taken = self.public_sites()?.into_iter().any( |other| {
			( other.app , other.name.as_str() ) != ( app , name )
				&& other.allowed.is_some_and( |allowed| allowed.host() == now.host() )
		});
		if is_taken {
			let message = "Another site is still at this address. Allow its change first.";
			return Err( Failure::not_possible( message ).into() );
		}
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

/// The sites that the owner allowed, for what a restore has to know.
pub( crate ) fn standing( tx: &Tx ) -> Result<Marks> {
	let mut found = Marks::new();
	for ( place , record ) in tx.all::<Record>( APPS )? {
		let app = Uuid::from_slice( &place )?;
		found.extend(
			record.sites.iter().map( |( name , site )| ( format!( "{app} {name}" ) , site.sum() ) ) ,
		);
	}
	Ok( found )
}

/// Has the owner allow the sites again that are not among these as they are.
pub( crate ) fn end_others( tx: &WriteTx , standing: &Marks ) -> Result<usize> {
	let mut ended = 0;
	for ( place , mut record ) in tx.all::<Record>( APPS )? {
		let ( app , before ) = ( Uuid::from_slice( &place )? , record.sites.len() );
		record
			.sites
			.retain( |name , site| standing.get( &format!( "{app} {name}" ) ) == Some( &site.sum() ) );
		if record.sites.len() < before {
			ended += before - record.sites.len();
			tx.put( APPS , &place , &record )?;
		}
	}
	Ok( ended )
}
