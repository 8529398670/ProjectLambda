//! What somebody outside, or an app, can use as long as it is there: webhooks, drop boxes, connected
//! services and public sites. A backup has them as they were that night, so whoever restores one has
//! to know which of them still stood later. Schedules are not among them: apps make and remove them
//! all day, and they reach nothing that their account does not.

use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::people::People;
use crate::store::Tx;
use crate::{ apps , hooks , links , services , sites };

/// By the names of what there is, what stands for how it was.
pub( crate ) type Marks = BTreeMap<String , String>;

/// All of it, at one moment.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Standing {
	services: Marks ,
	sites: Marks ,
	shown: BTreeMap<Uuid , sites::Shown> ,
	instances: BTreeMap<Uuid , Inside> ,
}

/// That of one instance.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
struct Inside {
	incoming: Marks ,
	outgoing: Marks ,
	boxes: Marks ,
}

impl Standing {
	/// Reads that of the host.
	pub fn of_host( tx: &Tx ) -> Result<Self> {
		let ( services , sites ) = ( services::standing( tx )? , apps::public::standing( tx )? );
		Ok( Self { services , sites , shown: sites::shown( tx )? , ..Self::default() } )
	}

	/// Adds that of an instance, with the webhooks that its `config.yaml` has.
	pub fn add( &mut self , instance: Uuid , tx: &Tx , webhooks: &hooks::All ) -> Result<()> {
		let ( outgoing , incoming ) = webhooks;
		let inside = Inside {
			incoming: hooks::incoming::standing( tx , incoming )? ,
			outgoing: hooks::standing( outgoing ) ,
			boxes: links::standing( tx )? ,
		};
		self.instances.insert( instance , inside );
		Ok( () )
	}

	/// Ends what is there and did not stand any more, or not as it is, and says how much that was.
	pub fn keep( &self , people: &People , now: Timestamp ) -> Result<usize> {
		let mut ended = people.database().update( |tx| {
			Ok( services::end_others( tx , &self.services )?
				+ apps::public::end_others( tx , &self.sites )?
				+ sites::take_down_others( tx , &self.shown , now )? )
		})?;
		let none = Inside::default();
		for instance in people.instances() {
			let inside = self.instances.get( &instance.id ).unwrap_or( &none );
			ended += hooks::incoming::end_others( people , &instance , &inside.incoming )?;
			ended += hooks::end_others( people , &instance , &inside.outgoing )?;
			ended += instance.database.update( |tx| links::end_others( tx , &inside.boxes , now ) )?;
		}
		Ok( ended )
	}
}
