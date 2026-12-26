use std::sync::Arc;

use anyhow::Result;

use super::People;
use super::device::Device;
use super::holders::not_the_owner;
use super::links::OpensDocs;
use super::sessions::Ends;
use crate::json::Json;
use crate::names;
use crate::owner::{ Change , Whose , read_id };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

impl People {
	/// Adds the verbs for signing in, for setup and for one's own session.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Do = fn( &People , &mut Call , &Input ) -> Result<Json>;
		let anyone =
			|name , changes| Verb { name , callers: &[ Kind::Anyone ] , changes , before_setup: true };
		let session = |name , changes , before_setup| Verb {
			name ,
			callers: &[ Kind::Session ] ,
			changes ,
			before_setup ,
		};
		let verbs: [ ( Verb , Do ); 28 ] = [
			( session( "accounts.last" , true , false ) , |people , call , input| {
				people.note_account( call , input )?;
				Ok( Json::Null )
			} ) ,
			( session( "accounts.list" , false , false ) , |people , call , _| {
				people.list_accounts( call )
			} ) ,
			( session( "accounts.make" , true , false ) , |people , call , input| {
				people.make_account( call , input )
			} ) ,
			( session( "app_keys.read" , false , false ) , |people , call , _| {
				people.read_app_keys( call )
			} ) ,
			( session( "app_keys.save" , true , false ) , |people , call , input| {
				people.save_app_keys( call , input )?;
				Ok( Json::Null )
			} ) ,
			( session( "devices.end" , true , false ) , |people , call , input| {
				people.end_devices( call.signed_in()? , read_ends( input )? )?;
				Ok( Json::Null )
			} ) ,
			( session( "devices.list" , false , false ) , |people , call , _| {
				people.devices( call.signed_in()? )
			} ) ,
			( anyone( "holders.sign_in" , true ) , |people , call , input| {
				people.sign_in_with_holder( input , call )
			} ) ,
			( anyone( "invites.join" , true ) , |people , call , input| people.join( call , input ) ) ,
			( anyone( "invites.look" , false ) , |people , call , input| {
				people.look_at_invite( call , input )
			} ) ,
			( session( "invites.make" , true , false ) , |people , call , input| {
				people.make_invite( call , input )
			} ) ,
			( session( "invites.waiting" , false , false ) , |people , call , _| {
				people.waiting( call.signed_in()? )
			} ) ,
			( anyone( "links.look" , false ) , |people , call , input| {
				people.look( input.text( "link" )? , call )
			} ) ,
			( anyone( "links.use" , true ) , |people , call , input| {
				people.use_link( input.text( "link" )? , Device::read( input )?.as_ref() , call )
			} ) ,
			( session( "look.save" , true , false ) , |people , call , input| {
				people.save_look( call , input )
			} ) ,
			( session( "owner.publish" , true , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.publish_owner( call.signed_in()? , input )?;
				Ok( Json::Null )
			} ) ,
			( session( "owner.read" , false , true ) , |people , call , input| {
				people.read_owner( call , input.optional_number( "from" )? )
			} ) ,
			( session( "owner.save" , true , false ) , |people , call , input| {
				people.change_list( call.signed_in()? , input )?;
				Ok( Json::Null )
			} ) ,
			( anyone( "passes.use" , true ) , |people , call , input| people.use_pass( input , call ) ) ,
			(
				Verb {
					name: "people.me" ,
					callers: &[ Kind::Page , Kind::Lambda ] ,
					changes: false ,
					before_setup: false ,
				} ,
				|people , call , _| people.me_in_instance( call ) ,
			) ,
			( session( "person.vouch" , true , false ) , |people , call , input| {
				people.vouch( call.signed_in()? , input )?;
				Ok( Json::Null )
			} ) ,
			( session( "restores.make" , true , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.make_restore( call.signed_in()? , input )
			} ) ,
			( session( "restores.read" , false , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.read_restore( input )
			} ) ,
			( session( "session.me" , false , true ) , |people , call , _| people.me( call ) ) ,
			( session( "session.new_link" , true , false ) , |people , call , input| {
				let docs = OpensDocs::read( input )?;
				Ok( people.new_link( Some( call.signed_in()? ) , docs , None )?.into() )
			} ) ,
			( session( "session.sign_out" , true , true ) , |people , call , _| people.sign_out( call ) ) ,
			( session( "shortcuts.save" , true , false ) , |people , call , input| {
				people.save_shortcut( call , input )
			} ) ,
			( session( "setup.finish" , true , true ) , |people , call , input| {
				let name = read_name( input , "name" )?;
				let instance = read_name( input , "instance" )?;
				let owner = input.value( "owner" ).map( |_| input.object( "owner" ) ).transpose()?;
				let owner = owner
					.map( |owner| Change::read( &owner.clone().into() , Whose::Owner ) )
					.transpose()?;
				people.finish_setup( call.signed_in()?.person , &name , &instance , owner )?;
				Ok( Json::Null )
			} ) ,
		];
		for ( verb , run ) in verbs {
			let people = Arc::clone( self );
			if !NOTED.contains( &verb.name ) {
				registry.add( verb , move |call , input| run( &people , call , input ) );
				continue;
			}
			registry.add( verb , move |call , input| {
				let about = if verb.name == "devices.end" && input.value( "id" ).is_some() {
					people.name_of_device( read_id( input )? )?
				} else if [ "person.vouch" , "restores.make" ].contains( &verb.name ) {
					people
						.name_of_person( input.optional_text( "person" )?.unwrap_or_default() )?
				} else if verb.name == "accounts.make" {
					// Without one the verb itself says what is wrong.
					input.optional_text( "name" )?.unwrap_or_default().to_owned()
				} else {
					String::new()
				};
				let answer = run( &people , call , input )?;
				people.note( call , verb.name , &about )?;
				Ok( answer )
			} );
		}
	}
}

impl People {
	/// Before anything that was sent is looked at.
	fn check_owner( &self , call: &Call ) -> Result<()> {
		if self.is_owner( call.signed_in()?.person )? {
			Ok( () )
		} else {
			Err( not_the_owner().into() )
		}
	}
}

/// What goes in the activity log. Every new session is in it by itself.
pub( crate ) const NOTED: [ &str; 9 ] = [
	"accounts.make" ,
	"devices.end" ,
	"invites.make" ,
	"owner.save" ,
	"person.vouch" ,
	"restores.make" ,
	"session.new_link" ,
	"session.sign_out" ,
	"setup.finish" ,
];

/// Reads one device, or `others: true`.
fn read_ends( input: &Input ) -> Result<Ends , Failure> {
	let others = match input.value( "others" ) {
		None => return Ok( Ends::One( read_id( input )? ) ) ,
		Some( others ) => others ,
	};
	if input.value( "id" ).is_some() || *others != Json::from( true ) {
		return Err( Failure::bad_input( "others" , "Give one id, or others as true." ) );
	}
	Ok( Ends::Others )
}

pub( super ) fn read_name( input: &Input , field: &str ) -> Result<String , Failure> {
	names::clean( input.text( field )? )
		.ok_or_else( || Failure::bad_input( field , "Write a name of at most 80 characters." ) )
}
