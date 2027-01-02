//! The Collections screen.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;

use super::draft::{ Draft , show };
use super::{ Manage , id_in , optional_id };
use crate::attached;
use crate::collections::{ self , Collection };
use crate::docs::Docs;
use crate::json::Json;
use crate::people::Instance;
use crate::wire::{ Call , Failure , Input };
use crate::yaml::Problem;

fn answer( id: Json , problems: &[ Problem ] ) -> Json {
	Json::object( [ ( "id" , id ) , ( "problems" , show( problems ) ) ] )
}

/// Something that is wrong with the whole text.
fn whole( message: String ) -> Vec<Problem> {
	vec![ Problem { line: 0 , message } ]
}

impl Manage {
	/// Every collection of every instance.
	pub( super ) fn all_collections( &self , call: &Call , _: &Input ) -> Result<Json> {
		let accounts = self.people().accounts_of( call.signed_in()?.person )?;
		let mut items = Vec::new();
		for id in self.people().instance_names().into_values() {
			let Some( instance ) = self.people().instance( id ) else { continue };
			let own: Vec<_> = accounts.iter().filter( |member| member.instance == id ).collect();
			for collection in instance.collections.all() {
				let state =
					instance.database.view( |tx| Collection::state( tx , collection.id ) )?;
				let own = own.iter().map( |member| {
					let mode = state.modes.get( &member.id ).map( |mode| mode.to_json( member.id ) );
					Json::object( [
						( "id" , member.id.into() ) ,
						( "name" , member.name.as_str().into() ) ,
						( "mode" , mode.into() ) ,
					])
				});
				items.push( Json::object( [
					( "id" , collection.id.into() ) ,
					( "name" , collection.name.as_str().into() ) ,
					( "instance" , instance.to_json() ) ,
					// The owner's own there, each with what it signed about this collection.
					( "accounts" , Json::List( own.collect() ) ) ,
					( "text" , instance.collections.text( collection.id )?.into() ) ,
					( "new_docs" , collection.encryption.as_str().into() ) ,
					( "has_sealed" , state.has_sealed.into() ) ,
					( "is_written" , collection.is_written().into() ) ,
					( "used_by" , self.users_of( &instance , &collection.name ).into() ) ,
				]));
			}
		}
		let names = self.people().instance_names().into_values();
		let instances = names.filter_map( |id| Some( self.people().instance( id )?.to_json() ) );
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			( "instances" , Json::List( instances.collect() ) ) ,
		]))
	}

	/// The pages and lambdas that list a collection and can be used in its instance.
	fn users_of( &self , instance: &Instance , name: &str ) -> Vec<String> {
		let places = self.apps().places();
		let is_here = |id| places.get( id ).is_some_and( |all| all.contains( &instance.id ) );
		let pieces = self.apps().pieces().all();
		let own =
			pieces.iter().filter( |one| one.collections.contains_key( name ) && is_here( &one.id ) );
		own.map( |piece| piece.name.clone() ).collect::<BTreeSet<_>>().into_iter().collect()
	}

	fn collection( &self , input: &Input ) -> Result<( Arc<Instance> , Arc<Collection> )> {
		let instance = self.instance( input )?;
		let found = instance.collections.by_id( id_in( input , "id" )? );
		let found = found.ok_or_else( || Failure::not_found( "There is no such collection." ) )?;
		Ok( ( instance , found ) )
	}

	/// How many docs and files are in one, and what they take.
	pub( super ) fn count_collection( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( instance , collection ) = self.collection( input )?;
		let size = Docs::size_of( &instance , collection.id )?;
		let sizes = instance.database.view( attached::sizes )?;
		let files = sizes.get( &collection.id ).copied().unwrap_or_default();
		let ( copies , trash ) = Docs::size_of_old( &instance , collection.id )?;
		Ok( Json::object( [
			( "docs" , size.docs.into() ) ,
			( "sealed" , size.sealed.into() ) ,
			( "bytes" , size.bytes.into() ) ,
			( "files" , files.count.into() ) ,
			( "file_bytes" , files.bytes.into() ) ,
			( "copy_bytes" , copies.into() ) ,
			( "trash_bytes" , ( trash + files.trash ).into() ) ,
		]))
	}

	pub( super ) fn look_at_collection( &self , _: &Call , input: &Input ) -> Result<Json> {
		let draft = Draft::read( input )?;
		let found = collections::check( &draft.text ).map( |( .. , warnings )| warnings );
		Ok( draft.show( found ) )
	}

	pub( super ) fn save_collection( &self , call: &Call , input: &Input ) -> Result<Json> {
		let draft = Draft::read( input )?;
		if let Some( problem ) = draft.problem {
			return Ok( answer( Json::Null , &[ problem ] ) );
		}
		let ( name , is_throwaway ) = match collections::check( &draft.text ) {
			Ok( ( name , keep , _ ) ) => ( name , keep.is_throwaway ) ,
			Err( problems ) => return Ok( answer( Json::Null , &problems ) ) ,
		};
		let ( writers , storage ) = collections::written_in( &draft.text );
		let has_writers = writers.is_some();
		if has_writers && self.instance( input )?.follows().closes_others() {
			let message =
				"The host opens nothing in this instance, so no lambda can keep docs there.";
			return Ok( answer( Json::Null , &whole( message.to_owned() ) ) );
		}
		let usual = self.people().usual_storage();
		if storage.is_some_and( |most| most > usual )
			&& !self.people().is_owner( call.signed_in()?.person )?
		{
			return Err( Failure::not_allowed( "Only the owner can give it more storage." ).into() );
		}
		if optional_id( input , "id" )?.is_none() {
			let instance = self.instance( input )?;
			if instance.collections.find( &name ).is_some() {
				let taken = format!( "There is already a collection with the name {name}." );
				return Ok( answer( Json::Null , &whole( taken ) ) );
			}
			let made = instance.collections.add( &draft.text , &instance.database )?;
			self.find_writers( &instance )?;
			return Ok( answer( made.id.into() , &[] ) );
		}
		let ( instance , old ) = self.collection( input )?;
		if instance.collections.text( old.id )? != input.text( "base" )? {
			return Err( Failure::changed( None ).into() );
		}
		if name != old.name {
			let users = self.users_of( &instance , &old.name );
			if !users.is_empty() {
				let message = format!(
					"It cannot get another name while these use it: {}." ,
					users.join( ", " )
				);
				return Ok( answer( Json::Null , &whole( message ) ) );
			}
		}
		// Nothing old is kept there from now on.
		let ends_old = is_throwaway && !old.keep.is_throwaway;
		if ends_old && !input.flag( "is_sure" )? && Docs::size_of( &instance , old.id )?.docs > 0 {
			let message = "Its old copies and its trash are deleted for good with this.";
			return Err( Failure::not_sure( message ).into() );
		}
		let turns = has_writers != old.is_written();
		if turns && !input.flag( "is_sure" )? {
			let count = Docs::size_of( &instance , old.id )?.docs;
			if count > 0 {
				let message = if has_writers {
					"All docs there belong to the collection from then on, and only its lambdas change them."
				} else {
					"All docs there belong to people again from then on."
				};
				let failure = Failure::not_sure( message ).with( "docs" , count );
				return Err( failure.with( "has_writers" , has_writers ).into() );
			}
		}
		let changed = if turns {
			let own = self.people().member( call.signed_in()?.person , instance.id , None )?;
			let docs = &self.engine.host().docs;
			docs.change_writers( &instance , &old , &draft.text , own.map( |own| own.id ) )?
		} else {
			instance.collections.change( &old , &draft.text , &instance.database )?
		};
		if changed.is_ok() {
			self.find_writers( &instance )?;
		}
		Ok( match changed {
			Ok( new ) => {
				if ends_old {
					let ( host , now ) = ( self.engine.host() , Timestamp::now() );
					host.docs.shorten( &instance , &new , ( true , true ) , now )?;
					host.attached.empty_trash( &instance , &new , now )?;
				}
				answer( new.id.into() , &[] )
			}
			Err( message ) => answer( Json::Null , &whole( message ) ) ,
		})
	}

	/// Notes the UUIDs of the lambdas that collections list by name, so that another one that gets the
	/// name later cannot write there.
	fn find_writers( &self , instance: &Instance ) -> Result<()> {
		let pieces = self.apps().pieces();
		instance.collections.find_writers( &instance.database , |name| pieces.id_of( name ) )
	}

	/// What was deleted where only lambdas write. Nobody else could bring it back.
	pub( super ) fn written_trash( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( instance , collection ) = self.collection( input )?;
		self.engine.host().docs.written_trash( &instance , &collection , input )
	}

	pub( super ) fn restore_written( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( instance , collection ) = self.collection( input )?;
		self.engine.host().docs.restore_written( &instance , &collection , input.text( "doc" )? )
	}

	/// Puts one out of reach with all that is in it, unless something still uses it. It can
	/// come back.
	pub( super ) fn remove_collection( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( instance , collection ) = self.collection( input )?;
		let users = self.users_of( &instance , &collection.name );
		if !users.is_empty() {
			let message = format!( "These still use it: {}." , users.join( ", " ) );
			return Err( Failure::not_allowed( &message ).into() );
		}
		self.engine.host().docs.remove_collection( &instance , &collection , Timestamp::now() )?;
		Ok( Json::object( [] ) )
	}

	/// Saves what the owner signed about who can read their docs there.
	pub( super ) fn set_mode( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , collection ) = self.collection( input )?;
		let ( person , account ) = ( call.signed_in()?.person , optional_id( input , "account" )? );
		let member = self.people().member( person , instance.id , account )?;
		let account =
			member.ok_or_else( || Failure::not_allowed( "You have no account there." ) )?.id;
		self.engine.host().docs.save_mode( &instance , collection.id , account , None , input )
	}
}
