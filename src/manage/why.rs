//! Why can't they open this? An admin picks an app or pastes a link, and gets the first rule that
//! refuses. The rules are those that a real request goes through.

use anyhow::Result;

use super::{ Manage , optional_id };
use crate::apps::Target;
use crate::docs::what_keeps;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::people::{ Rank , Shut };
use crate::wire::{ Call , Input };

/// What is said of everything that is not in the admin's own instance, whether or not it is
/// anywhere else.
const NOTHING: &str = "no_such_thing";

fn answer( why: &str , more: Vec<( &'static str , Json )> ) -> Json {
	Json::object( [ ( "why" , why.into() ) ].into_iter().chain( more ) )
}

impl Manage {
	/// Looks why somebody cannot open an app or a link.
	pub( super ) fn why( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( account , instance , own ) = self.people().whom_to_explain( call , input )?;
		let target = match optional_id( input , "app" )? {
			Some( app ) => {
				// Only the owner knows of apps that an instance does not have.
				if !self.apps().is_in( app , instance.id ) {
					let is_known = own == Rank::Owner && self.apps().name_of( app ).is_some();
					return Ok( answer( if is_known { "no_app" } else { NOTHING } , Vec::new() ) );
				}
				Target { app , collections: Vec::new() , parts: Vec::new() }
			}
			None => match self.apps().target_of( input.text( "link" )? , &instance ) {
				Some( target ) => target ,
				None => return Ok( answer( NOTHING , Vec::new() ) ) ,
			} ,
		};
		let name = self.apps().name_of( target.app );
		let app = vec![ ( "app" , target.app.into() ) , ( "name" , name.into() ) ];
		let member = self.people().member_in( account )?;
		if member.is_over {
			return Ok( answer( "place_ended" , app ) );
		}
		if let Some( shut ) = self.people().what_shuts( &member , target.app )? {
			let why = match shut {
				Shut::Off => "off" ,
				Shut::Limited => "limited" ,
				Shut::Linked => "linked" ,
			};
			return Ok( answer( why , app ) );
		}
		// The first part of the link that is the ID of a doc.
		for part in &target.parts {
			for name in &target.collections {
				let Some( collection ) = instance.collections.find( name ) else { continue };
				let Some( ( owner , kept ) ) = what_keeps( &instance , &collection , part , account )?
				else {
					continue;
				};
				let mut more = app;
				if kept.is_some() {
					more.push( ( "owner" , self.name_in( instance.id , owner )?.into() ) );
				}
				return Ok( answer( kept.map_or( "opens" , |kept| kept.as_str() ) , more ) );
			}
		}
		Ok( answer( "opens" , app ) )
	}

	/// What an account of an instance is called there.
	fn name_in( &self , instance: Uuid , account: Uuid ) -> Result<Option<String>> {
		let all = self.people().others_in( instance , true )?;
		Ok( all.into_iter().find( |one| one.id == account ).map( |one| one.name ) )
	}
}
