//! What the portal of a packed app needs of the owner, their links and their sessions.

use std::time::Duration;

use anyhow::Result;

use super::links::{ self , Link };
use super::sessions::{ Way , end_session };
use super::{ People , find_owner };
use crate::encryption::Uuid;
use crate::store::{ LINKS , SESSIONS , Tx , WriteTx };

impl People {
	/// The name of the owner, once the host is set up.
	pub( crate ) fn owner_name( &self ) -> Result<Option<String>> {
		self.database.view( |tx| {
			Ok( find_owner( tx )?
				.filter( |( _ , owner )| owner.setup_done )
				.map( |( _ , owner )| owner.name ) )
		})
	}

	/// Makes a link for the owner that opens no docs and works for `most` or less. There is none
	/// before the host is set up, because whoever used it would become the owner.
	pub( crate ) fn short_owner_link(
		&self ,
		tx: &WriteTx ,
		most: Duration ,
	) -> Result<Option<( Uuid , Link )>> {
		let Some( ( owner , person ) ) = find_owner( tx )? else { return Ok( None ) };
		if !person.setup_done {
			return Ok( None );
		}
		let who = links::For {
			person: Some( owner ) ,
			made_by: None ,
			docs: None ,
			site: None ,
			restores: None ,
			helper: None ,
			icon: None ,
		};
		self.write_link( tx , who , self.settings.link_lasts.min( most ) ).map( Some )
	}
}

/// Leaves only the links and the sessions that still are there.
pub( crate ) fn keep_those_left(
	tx: &Tx ,
	links: &mut Vec<Uuid> ,
	sessions: &mut Vec<Uuid> ,
) -> Result<()> {
	for ( bucket , all ) in [ ( LINKS , links ) , ( SESSIONS , sessions ) ] {
		let there = tx.places( bucket , &[] , None , usize::MAX )?;
		all.retain( |id| there.iter().any( |place| place == id.as_bytes() ) );
	}
	Ok( () )
}

/// Ends these links and sessions, with everything that came from them.
pub( crate ) fn end_all_of( tx: &WriteTx , links: &[ Uuid ] , sessions: &[ Uuid ] ) -> Result<()> {
	for link in links {
		tx.delete( LINKS , link.as_bytes() )?;
	}
	for session in sessions {
		end_session( tx , *session , Way::Removed )?;
	}
	Ok( () )
}
