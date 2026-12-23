use std::sync::Arc;

use anyhow::Result;

use super::People;
use super::device::Device;
use super::links::OpensDocs;
use crate::json::Json;
use crate::names;
use crate::owner::Change;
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
		let verbs: [ ( Verb , Do ); 10 ] = [
			( anyone( "holders.sign_in" , true ) , |people , call , input| {
				people.sign_in_with_holder( input , call )
			} ) ,
			( anyone( "links.look" , false ) , |people , call , input| {
				people.look( input.text( "link" )? , call )
			} ) ,
			( anyone( "links.use" , true ) , |people , call , input| {
				people.use_link( input.text( "link" )? , Device::read( input )?.as_ref() , call )
			} ) ,
			( session( "owner.read" , false , true ) , |people , call , input| {
				people.read_owner( call.signed_in()? , input.optional_number( "from" )? )
			} ) ,
			( session( "owner.save" , true , false ) , |people , call , input| {
				people.change_owner( call.signed_in()?.person , Change::read( input )? )?;
				Ok( Json::Null )
			} ) ,
			(
				Verb {
					name: "people.me" ,
					callers: &[ Kind::Page , Kind::Lambda ] ,
					changes: false ,
					before_setup: false ,
				} ,
				|people , call , _| people.me_in_instance( call ) ,
			) ,
			( session( "session.me" , false , true ) , |people , call , _| people.me( call ) ) ,
			( session( "session.new_link" , true , false ) , |people , call , input| {
				let person = call.signed_in()?.person;
				Ok( people.new_link( Some( person ) , OpensDocs::read( input )? )?.into() )
			} ) ,
			( session( "session.sign_out" , true , true ) , |people , call , _| people.sign_out( call ) ) ,
			( session( "setup.finish" , true , true ) , |people , call , input| {
				let name = read_name( input , "name" )?;
				let instance = read_name( input , "instance" )?;
				let owner = input.value( "owner" ).map( |_| input.object( "owner" ) ).transpose()?;
				let owner =
					owner.map( |owner| Change::read( &owner.clone().into() ) ).transpose()?;
				people.finish_setup( call.signed_in()?.person , &name , &instance , owner )?;
				Ok( Json::Null )
			} ) ,
		];
		for ( verb , run ) in verbs {
			let people = Arc::clone( self );
			registry.add( verb , move |call , input| run( &people , call , input ) );
		}
	}
}

fn read_name( input: &Input , field: &str ) -> Result<String , Failure> {
	names::clean( input.text( field )? )
		.ok_or_else( || Failure::bad_input( field , "Write a name of at most 80 characters." ) )
}
