//! Opens docs for one call. The host has the keys of host-readable docs, and a keyed call
//! brings those of some others.

use std::rc::Rc;

use anyhow::{ Context as _ , Result };

use super::escrow::Escrow;
use super::fields::pick;
use super::paths::Path;
use super::read::describe;
use super::{ Meta , doc_key , doc_place , mirrored , parse_body , rights , sight_in };
use crate::collections::Collection;
use crate::encryption::{ Uuid , open_body };
use crate::json::{ Json , Object };
use crate::lambdas::Keyed;
use crate::lists::Sight;
use crate::people::Instance;
use crate::room::Held;
use crate::store::Tx;
use crate::wire::Call;

/// Shows a doc of an export as the owner's browser gets any doc.
pub( super ) fn show_all(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	doc: Uuid ,
	meta: &Meta ,
) -> Result<Json> {
	let reader = Reader {
		tx ,
		instance ,
		collection ,
		keyed: None ,
		escrow: None ,
		gives_sealed: true ,
		sight: None ,
		hides: false ,
	};
	reader.show( doc , meta , None )?.context( "a doc of the export does not open" )
}

/// What is in a doc that the host can read, for something that the host itself does.
pub( super ) fn data_for_host(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	( doc , meta ): ( Uuid , &Meta ) ,
) -> Result<Option<Object>> {
	let reader = Reader {
		tx ,
		instance ,
		collection ,
		keyed: None ,
		escrow: None ,
		gives_sealed: false ,
		sight: None ,
		hides: false ,
	};
	Ok( reader.data( doc , meta )?.map( |( data , _ )| data ) )
}

/// Opens the docs of one collection for one call.
pub( super ) struct Reader<'a> {
	pub tx: &'a Tx ,
	pub instance: &'a Instance ,
	pub collection: Uuid ,
	pub keyed: Option<&'a Keyed> ,
	/// What the host can open by itself.
	pub escrow: Option<Rc<Escrow<'a>>> ,
	/// Whether the caller opens sealed docs itself, as the shell does for a page.
	pub gives_sealed: bool ,
	/// Whose rights are shown with a doc that others have too.
	pub sight: Option<Sight<'a>> ,
	/// Whether the caller has no account, and learns of nobody who has one.
	pub hides: bool ,
}

impl<'a> Reader<'a> {
	pub fn new(
		tx: &'a Tx ,
		instance: &'a Instance ,
		collection: &Collection ,
		call: &'a Call ,
	) -> Result<Self> {
		let keyed = call.reach().ok().and_then( |reach| reach.keyed.as_deref() );
		let gives_sealed = call.caller.is_page();
		let sight = call.reach().ok().map( |reach| sight_in( tx , reach , collection ) );
		let hides = call.reach().is_ok_and( |reach| reach.visit.is_some() );
		let escrow = match call.reach() {
			Ok( reach ) => Escrow::of( tx , instance , reach )? ,
			Err( _ ) => None ,
		};
		Ok( Self {
			tx ,
			instance ,
			collection: collection.id ,
			keyed ,
			escrow ,
			gives_sealed ,
			sight ,
			hides ,
		})
	}

	/// What is in a doc. There is nothing if this call cannot open it.
	pub fn data( &self , doc: Uuid , meta: &Meta ) -> Result<Option<( Object , Held )>> {
		self.data_of( doc , meta , &self.body( doc )? )
	}

	/// The same for any state of a doc.
	pub fn data_of( &self , doc: Uuid , meta: &Meta , body: &[ u8 ] ) -> Result<Option<( Object , Held )>> {
		let key = if meta.sealed.is_some() {
			let given = self.keyed.and_then( |keyed| keyed.key( self.collection , doc ) );
			let found = match ( given , &self.escrow ) {
				( None , Some( escrow ) ) => escrow.key( self.collection , doc , meta )? ,
				( given , _ ) => given ,
			};
			let Some( key ) = found else { return Ok( None ) };
			key
		} else {
			doc_key( self.instance , doc , meta )?
		};
		match open_body( &key , doc , meta.revision , body ) {
			Ok( body ) => parse_body( &body ).map( Some ) ,
			// The key can be from before another device gave the doc a new one.
			Err( _ ) if meta.sealed.is_some() => Ok( None ) ,
			Err( error ) => Err( error ).context( "the body of a doc" ) ,
		}
	}

	/// Makes a doc as the caller sees it, with only the chosen fields if there are any.
	/// There is nothing if this call cannot open it.
	pub fn show( &self , doc: Uuid , meta: &Meta , chosen: Option<&[ Path ]> ) -> Result<Option<Json>> {
		self.show_as( doc , meta , &self.body( doc )? , chosen )
	}

	/// The same for any state of a doc.
	pub fn show_as(
		&self ,
		doc: Uuid ,
		meta: &Meta ,
		body: &[ u8 ] ,
		chosen: Option<&[ Path ]> ,
	) -> Result<Option<Json>> {
		let whose = Sight::new( self.tx , meta.owner );
		let sight = self.sight.as_ref().unwrap_or( &whose );
		let mut shown = describe( sight , meta , ( self.collection , doc ) , self.hides )?;
		// A page can offer to make one that nothing else changes.
		if mirrored::is_locked( self.tx , doc )? {
			shown.insert( "is_mirrored".to_owned() , true.into() );
		}
		if let Some( sight ) = self.sight.as_ref().filter( |_| meta.list.is_some() )
			&& let Some( own ) = rights( sight , meta )?
		{
			shown.insert( "can".to_owned() , own.can.as_str().into() );
		}
		if let Some( sealed ) = meta.sealed.as_ref().filter( |_| self.gives_sealed ) {
			shown.insert( "sealed".to_owned() , sealed.show( meta , body , self.hides ) );
			return Ok( Some( Json::Object( shown ) ) );
		}
		let Some( ( mut data , _held ) ) = self.data_of( doc , meta , body )? else { return Ok( None ) };
		if let Some( chosen ) = chosen {
			data = pick( &data , chosen );
		}
		shown.insert( "data".to_owned() , Json::Object( data ) );
		Ok( Some( Json::Object( shown ) ) )
	}

	fn body( &self , doc: Uuid ) -> Result<Vec<u8>> {
		self.tx.body( &doc_place( self.collection , doc ) )?.context( "a doc has no body" )
	}
}
