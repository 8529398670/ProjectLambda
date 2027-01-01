use std::sync::Arc;

use anyhow::Result;

use super::People;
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
		let verbs: [ ( Verb , Do ); 71 ] = [
			( session( "accounts.last" , true , false ) , |people , call , input| {
				people.note_account( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "accounts.list" , false , false ) , |people , call , _| {
				people.list_accounts( call )
			}) ,
			( session( "accounts.save_key" , true , false ) , |people , call , input| {
				people.save_account_key( call , input )
			}) ,
			( session( "accounts.make" , true , false ) , |people , call , input| {
				people.make_account( call , input )
			}) ,
			( session( "app_keys.read" , false , false ) , |people , call , _| {
				people.read_app_keys( call )
			}) ,
			( session( "app_keys.save" , true , false ) , |people , call , input| {
				people.save_app_keys( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "devices.end" , true , false ) , |people , call , input| {
				people.end_devices( call.signed_in()? , read_ends( input )? )?;
				Ok( Json::Null )
			}) ,
			( session( "devices.list" , false , false ) , |people , call , _| {
				people.devices( call.signed_in()? )
			}) ,
			( anyone( "holders.sign_in" , true ) , |people , call , input| {
				people.sign_in_with_holder( input , call )
			}) ,
			( session( "instances.limits" , false , false ) , |people , call , input| {
				people.show_limits( call , input )
			}) ,
			( session( "instances.set_limits" , true , false ) , |people , call , input| {
				people.save_limits( call , input )
			}) ,
			( session( "invites.accept" , true , false ) , |people , call , input| {
				people.accept( call , input )
			}) ,
			( session( "invites.cancel" , true , false ) , |people , call , input| {
				people.cancel_invite( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "invites.extend" , true , false ) , |people , call , input| {
				people.extend_invite( call , input )
			}) ,
			( anyone( "invites.join" , true ) , |people , call , input| people.join( call , input ) ) ,
			( session( "invites.list" , false , false ) , |people , call , input| {
				people.list_invites( call , input )
			}) ,
			( anyone( "invites.look" , false ) , |people , call , input| {
				people.look_at_invite( call , input )
			}) ,
			( session( "invites.make" , true , false ) , |people , call , input| {
				people.make_invite( call , input )
			}) ,
			( anyone( "invites.return" , true ) , |people , call , input| {
				people.return_with_pin( input , call )
			}) ,
			( session( "invites.waiting" , false , false ) , |people , call , _| {
				people.waiting( call.signed_in()? )
			}) ,
			( anyone( "links.look" , false ) , |people , call , input| {
				people.look( input.text( "link" )? , call )
			}) ,
			( anyone( "links.use" , true ) , |people , call , input| {
				people.use_link( input.text( "link" )? , input , call )
			}) ,
			( session( "look.save" , true , false ) , |people , call , input| {
				people.save_look( call , input )
			}) ,
			( session( "maintenance.end" , true , false ) , |people , call , _| {
				people.check_owner( call )?;
				people.end_maintenance()?;
				Ok( Json::Null )
			}) ,
			( session( "maintenance.plan" , true , false ) , |people , call , input| {
				people.plan_maintenance( call , input )
			}) ,
			( session( "members.end_device" , true , false ) , |people , call , input| {
				people.end_device_of( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "members.list" , false , false ) , |people , call , input| {
				people.list_members( call , input )
			}) ,
			( session( "members.make_link" , true , false ) , |people , call , input| {
				people.help_link( call , input )
			}) ,
			( session( "members.places" , false , false ) , |people , call , _| people.managed( call ) ) ,
			( session( "members.reset_second" , true , false ) , |people , call , input| {
				people.reset_second( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "members.set_end" , true , false ) , |people , call , input| {
				people.set_end( call , input )
			}) ,
			( session( "members.set_limits" , true , false ) , |people , call , input| {
				people.set_limits( call , input )
			}) ,
			( session( "members.set_role" , true , false ) , |people , call , input| {
				people.set_role( call , input )
			}) ,
			( session( "members.unlock" , true , false ) , |people , call , input| {
				people.unlock( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "owner.publish" , true , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.publish_owner( call.signed_in()? , input )?;
				Ok( Json::Null )
			}) ,
			( session( "owner.read" , false , true ) , |people , call , input| {
				people.read_owner( call , input.optional_number( "from" )? )
			}) ,
			( session( "owner.save" , true , false ) , |people , call , input| {
				people.change_list( call.signed_in()? , input )?;
				Ok( Json::Null )
			}) ,
			( session( "notes.close" , true , false ) , |people , call , input| {
				people.close_note( call , input )
			}) ,
			( session( "notes.list" , false , false ) , |people , call , input| {
				people.list_notes( call , input )
			}) ,
			( session( "notes.remove" , true , false ) , |people , call , input| {
				people.remove_note( call , input )
			}) ,
			( session( "notes.save" , true , false ) , |people , call , input| {
				people.save_note( call , input )
			}) ,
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
			( session( "passkeys.add" , true , false ) , |people , call , input| {
				people.add_passkey( call , input )
			}) ,
			( session( "passkeys.remove" , true , false ) , |people , call , input| {
				people.remove_passkey( call , input )?;
				Ok( Json::Null )
			}) ,
			( anyone( "passkeys.sign_in" , true ) , |people , call , input| {
				people.sign_in_with_passkey( input , call )
			}) ,
			( session( "passwords.remove" , true , false ) , |people , call , _| {
				people.remove_password( call )?;
				Ok( Json::Null )
			}) ,
			( session( "passwords.set" , true , false ) , |people , call , input| {
				people.set_password( call , input )?;
				Ok( Json::Null )
			}) ,
			( anyone( "passwords.sign_in" , true ) , |people , call , input| {
				people.sign_in_with_password( input , call )
			}) ,
			( session( "person.read_help" , true , false ) , |people , call , _| {
				people.read_help( call )?;
				Ok( Json::Null )
			}) ,
			(
				Verb {
					name: "people.keys" ,
					callers: &[ Kind::Page ] ,
					changes: false ,
					before_setup: false ,
				} ,
				|people , call , input| people.show_keys( call , input ) ,
			) ,
			( session( "people.trust" , true , false ) , |people , call , input| {
				people.trust( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "person.publish" , true , false ) , |people , call , input| {
				people.publish_person( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "person.vouch" , true , false ) , |people , call , input| {
				people.vouch( call.signed_in()? , input )?;
				Ok( Json::Null )
			}) ,
			( session( "pins.remove" , true , false ) , |people , call , _| {
				people.remove_pin( call )?;
				Ok( Json::Null )
			}) ,
			( session( "pins.set" , true , false ) , |people , call , input| {
				people.set_pin( call , input )?;
				Ok( Json::Null )
			}) ,
			( session( "restores.make" , true , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.make_restore( call.signed_in()? , input )
			}) ,
			( session( "restores.read" , false , false ) , |people , call , input| {
				people.check_owner( call )?;
				people.read_restore( input )
			}) ,
			( session( "second.begin" , true , false ) , |people , call , input| {
				people.begin_codes( call , input )
			}) ,
			( session( "second.end" , true , false ) , |people , call , input| {
				people.end_codes( call , input )
			}) ,
			( session( "second.finish" , true , false ) , |people , call , input| {
				people.finish_codes( call , input )
			}) ,
			( session( "second.look" , false , false ) , |people , call , _| {
				people.look_at_second( call )
			}) ,
			( session( "second.new_codes" , true , false ) , |people , call , input| {
				people.new_codes( call , input )
			}) ,
			( session( "service_accounts.make" , true , false ) , |people , call , input| {
				people.make_service( call , input )
			}) ,
			( session( "session.me" , false , true ) , |people , call , _| people.me( call ) ) ,
			( session( "session.new_icon" , true , false ) , |people , call , input| {
				people.new_icon( call , input )
			}) ,
			( session( "session.new_link" , true , false ) , |people , call , input| {
				let docs = OpensDocs::read( input )?;
				Ok( people.new_link( Some( call.signed_in()? ) , docs , None )?.into() )
			}) ,
			( session( "session.sign_out" , true , true ) , |people , call , _| people.sign_out( call ) ) ,
			( anyone( "session.ways" , false ) , |people , _ , _| Ok( people.ways() ) ) ,
			( session( "shortcuts.save" , true , false ) , |people , call , input| {
				people.save_shortcut( call , input )
			}) ,
			( session( "setup.finish" , true , true ) , |people , call , input| {
				let name = read_name( input , "name" )?;
				let instance = read_name( input , "instance" )?;
				let owner = input.value( "owner" ).map( |_| input.object( "owner" ) ).transpose()?;
				let owner = owner
					.map( |owner| Change::read( &owner.clone().into() , Whose::Owner ) )
					.transpose()?;
				people.finish_setup( call.signed_in()?.person , &name , &instance , owner )?;
				Ok( Json::Null )
			}) ,
		];
		for ( verb , run ) in verbs {
			let people = Arc::clone( self );
			let run = move |people: &People , call: &mut Call , input: &Input| {
				let done = run( people , call , input )?;
				if FOLLOWED.contains( &verb.name ) {
					people.follow_pick()?;
				}
				Ok( done )
			};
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
				} else if verb.name.starts_with( "members." ) {
					people.name_of_account( input )?
				} else if [ "accounts.make" , "service_accounts.make" ].contains( &verb.name ) {
					// Without one the verb itself says what is wrong.
					input.optional_text( "name" )?.unwrap_or_default().to_owned()
				} else {
					String::new()
				};
				let answer = run( &people , call , input )?;
				people.note( call , verb.name , &about )?;
				Ok( answer )
			});
		}
	}
}

impl People {
	/// Before anything that was sent is looked at.
	pub( crate ) fn check_owner( &self , call: &Call ) -> Result<()> {
		if self.is_owner( call.signed_in()?.person )? {
			Ok( () )
		} else {
			Err( not_the_owner().into() )
		}
	}
}

/// After these there can be an account that the owner's pick says something about, or a new pick.
const FOLLOWED: [ &str; 5 ] =
	[ "accounts.make" , "invites.accept" , "invites.join" , "owner.save" , "setup.finish" ];

/// What goes in the activity log. Every new session is in it by itself.
pub( crate ) const NOTED: [ &str; 34 ] = [
	"accounts.make" ,
	"devices.end" ,
	"instances.set_limits" ,
	"invites.accept" ,
	"invites.cancel" ,
	"invites.extend" ,
	"invites.make" ,
	"maintenance.end" ,
	"maintenance.plan" ,
	"members.end_device" ,
	"members.make_link" ,
	"members.reset_second" ,
	"members.set_end" ,
	"members.set_limits" ,
	"members.set_role" ,
	"notes.remove" ,
	"notes.save" ,
	"members.unlock" ,
	"owner.save" ,
	"passkeys.add" ,
	"passkeys.remove" ,
	"passwords.remove" ,
	"passwords.set" ,
	"person.vouch" ,
	"pins.remove" ,
	"pins.set" ,
	"restores.make" ,
	"second.end" ,
	"second.finish" ,
	"second.new_codes" ,
	"service_accounts.make" ,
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
