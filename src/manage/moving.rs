//! Exports and imports.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;

use super::{ Manage , id_in , optional_id };
use crate::config::edit::{ self , New };
use crate::encryption::Uuid;
use crate::export::{ ForApp , Wanted };
use crate::json::Json;
use crate::people::Rank;
use crate::room::{ Held , HeldBytes , Share };
use crate::wire::{ Access , Beside , Call , Failure , Input };

fn read_wanted( input: &Input ) -> Result<Wanted , Failure> {
	let mut docs: BTreeMap<String , BTreeSet<String>> = BTreeMap::new();
	if input.value( "docs" ).is_some() {
		for one in input.list( "docs" )? {
			let wrong = || Failure::bad_input( "docs" , "Each doc needs a collection and an id." );
			let Json::Object( one ) = one else { return Err( wrong() ) };
			let ( Some( Json::Text( collection ) ) , Some( Json::Text( id ) ) ) =
				( one.get( "collection" ) , one.get( "id" ) )
			else {
				return Err( wrong() );
			};
			docs.entry( collection.clone() ).or_default().insert( id.clone() );
		}
	}
	Ok( Wanted {
		app: input.optional_text( "app" )?.map( str::to_owned ) ,
		collections: input
			.optional_texts( "collections" )?
			.unwrap_or_default()
			.into_iter()
			.collect() ,
		docs ,
		instance: optional_id( input , "instance" )? ,
		account: None ,
	})
}

fn name_of( wanted: &Wanted ) -> String {
	let first = wanted.app.iter().chain( &wanted.collections ).chain( wanted.docs.keys() ).next();
	first.cloned().unwrap_or_default()
}

/// Puts bytes beside an answer.
fn give( call: &mut Call , bytes: Vec<u8> , answer: Json ) -> Result<Json> {
	if call.came_beside.is_none() {
		let message = "The contents of a file do not come with this kind of request.";
		return Err( Failure::not_supported( message ).into() );
	}
	let mut held = Held::of( Share::Answers );
	if !held.grow( bytes.len() ) {
		return Err( Failure::no_room().into() );
	}
	call.gives_beside = Some( Beside::Piece( HeldBytes { bytes , held: Some( held ) } ) );
	Ok( answer )
}

impl Manage {
	pub( super ) fn all_exports( &self , _: &Call , _: &Input ) -> Result<Json> {
		Ok( Json::object( [ ( "items" , self.moving.show_exports( None )? ) ] ) )
	}

	pub( super ) fn make_export( &self , _: &Call , input: &Input ) -> Result<Json> {
		let wanted = read_wanted( input )?;
		let name = name_of( &wanted );
		let id = self.moving.make( &name , wanted , input.text( "passphrase" )? )?;
		Ok( Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) )
	}

	/// Begins a file with the docs of one person, for another host. People make it for themselves, and
	/// the owner for anybody.
	pub( super ) fn export_person( &self , call: &Call , input: &Input ) -> Result<Json> {
		let caller = call.signed_in()?.person;
		let account = id_in( input , "account" )?;
		let whose = self.people().person_of_account( account )?;
		if whose != Some( caller ) && !self.people().is_owner( caller )? {
			return Err( Failure::not_allowed( "You can only save your own docs." ).into() );
		}
		let name = self.people().member_in( account )?.name;
		let wanted = Wanted { account: Some( account ) , ..Wanted::default() };
		let id = self.moving.make_for( Some( caller ) , &name , wanted , input.text( "passphrase" )? )?;
		Ok( Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) )
	}

	pub( super ) fn own_exports( &self , call: &Call , _: &Input ) -> Result<Json> {
		let items = self.moving.show_exports( Some( call.signed_in()?.person ) )?;
		Ok( Json::object( [ ( "items" , items ) ] ) )
	}

	pub( super ) fn remove_export( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.moving.remove_export( id_in( input , "id" )? )?;
		Ok( Json::object( [] ) )
	}

	pub( super ) fn all_imports( &self , _: &Call , _: &Input ) -> Result<Json> {
		Ok( Json::object( [ ( "items" , self.moving.show_imports()? ) ] ) )
	}

	pub( super ) fn show_import( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.moving.show_import( id_in( input , "id" )? , optional_id( input , "account" )? )
	}

	pub( super ) fn begin_import( &self , _: &Call , input: &Input ) -> Result<Json> {
		let size = input.optional_number( "size" )?;
		let size = size.ok_or_else( || Failure::bad_input( "size" , "size is missing." ) )?;
		let id = self.moving.begin( input.text( "name" )? , size )?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}

	/// Takes a part of the file, which comes beside the call.
	pub( super ) fn send_import( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let missing =
			|| Failure::bad_request( "A part of the file has to come with this request." );
		let bytes = call.came_beside.take().ok_or_else( missing )?;
		let at = input.optional_number( "at" )?.unwrap_or_default();
		let arrived = self.moving.add_part( id_in( input , "id" )? , at , &bytes )?;
		Ok( Json::object( [ ( "arrived" , arrived.into() ) ] ) )
	}

	pub( super ) fn open_import( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.moving.open_import( id_in( input , "id" )? , input.text( "passphrase" )? )?;
		Ok( Json::object( [] ) )
	}

	pub( super ) fn take_import( &self , _: &Call , input: &Input ) -> Result<Json> {
		let for_app = match input.optional_text( "app" )?.unwrap_or( "skip" ) {
			"skip" => ForApp::Skip ,
			"add" => ForApp::Add( input.optional_text( "slug" )?.map( str::to_owned ) ) ,
			"replace" => ForApp::Replace ,
			_ => {
				return Err(
					Failure::bad_input( "app" , "app must be skip, add or replace." ).into()
				);
			}
		};
		self.moving.take_for( id_in( input , "id" )? , for_app , optional_id( input , "account" )? )?;
		Ok( Json::object( [] ) )
	}

	pub( super ) fn remove_import( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.moving.remove_import( id_in( input , "id" )? )?;
		Ok( Json::object( [] ) )
	}

	/// Makes this new host the one of the owner of an import.
	pub( super ) fn take_over( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.moving.take_over( id_in( input , "id" )? )?;
		Ok( Json::object( [] ) )
	}

	pub( super ) fn waiting_docs( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( id , collection ) = ( id_in( input , "id" )? , id_in( input , "collection" )? );
		self.moving.waiting( id , collection , optional_id( input , "after" )? )
	}

	pub( super ) fn waiting_done( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( id , collection ) = ( id_in( input , "id" )? , id_in( input , "collection" )? );
		let wrong = || Failure::bad_input( "docs" , "docs must be a list of IDs." );
		let docs = input.optional_texts( "docs" )?.ok_or_else( wrong )?;
		let docs = docs.iter().map( |doc| doc.parse() ).collect::<Result<Vec<Uuid> , _>>();
		self.moving.done( id , collection , &docs.map_err( |_| wrong() )? )?;
		Ok( Json::object( [] ) )
	}

	/// Gives a sealed piece of a file of an import, beside the answer.
	pub( super ) fn read_import( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let number = input.optional_number( "piece" )?.unwrap_or_default();
		let ( id , file ) = ( id_in( input , "id" )? , id_in( input , "file" )? );
		let bytes = self.moving.piece( id , file , number )?;
		give( call , bytes , Json::object( [ ( "file" , file.into() ) , ( "piece" , number.into() ) ] ) )
	}

	/// Gives the code of an app for its readable export: the names of its files, or one of them
	/// beside the answer.
	pub( super ) fn read_code( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let instance = self.managed_instance( call , input , Rank::InstanceAdmin )?;
		let no_app = || Failure::not_found( "There is no such app." );
		let app = input.text( "app" )?;
		let found = self.apps().contents( app , None )?.ok_or_else( no_app )?;
		if !self.apps().in_instance( instance.id ).iter().any( |( id , .. )| *id == found.id ) {
			return Err( no_app().into() );
		}
		let pieces = self.apps().pieces().all();
		let pieces = pieces.iter().filter( |piece| found.pieces.contains( &piece.id ) );
		let ( wanted , path ) = ( input.optional_text( "piece" )? , input.optional_text( "path" )? );
		let mut items = Vec::new();
		for piece in pieces.filter( |piece| wanted.is_none_or( |wanted| wanted == piece.name ) ) {
			let mut code = self.apps().pieces().code( piece.version )?;
			let Some( path ) = path else {
				for ( path , file ) in &code.files {
					items.push( Json::object( [
						( "piece" , piece.name.as_str().into() ) ,
						( "path" , path.as_str().into() ) ,
						( "size" , ( file.body.len() as u64 ).into() ) ,
					]));
				}
				continue;
			};
			let file = code.files.remove( path ).ok_or_else( Failure::no_file )?;
			return give( call , file.body.to_vec() , Json::object( [] ) );
		}
		// It says nothing of the other instances that have the app.
		let own = New::List( vec![ New::Text( instance.short_name() ) ] );
		let settings = edit::change( &found.text , &[ "instances" ] , Some( &own ) )?;
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "settings" , settings.into() ) ] ) )
	}

	/// Gives a key to the data of an app for its readable export, or to that of an import for what
	/// has to be saved by the browser.
	pub( super ) fn data_key( &self , call: &Call , input: &Input ) -> Result<Json> {
		if let Some( id ) = optional_id( input , "import" )? {
			let ( app , instance , names ) = self.moving.names( id )?;
			return self.apps().open_data(
				call ,
				app.unwrap_or( id ) ,
				( instance , None ) ,
				&names ,
				Access::Write ,
			);
		}
		let slug = input.text( "app" )?;
		let found = self.apps().contents( slug , optional_id( input , "instance" )? )?;
		let found = found.ok_or_else( || Failure::not_found( "There is no such app." ) )?;
		let shown = self.apps().open_data(
			call ,
			found.id ,
			( found.instance , optional_id( input , "account" )? ) ,
			&found.collections ,
			if input.flag( "write" )? { Access::Write } else { Access::Read } ,
		)?;
		let Json::Object( mut shown ) = shown else { return Ok( shown ) };
		shown.insert( "settings".to_owned() , found.text.into() );
		Ok( Json::Object( shown ) )
	}
}
