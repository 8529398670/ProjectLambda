//! Apps that have an address of their own, and how a browser gets in there.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::Result;

use super::open::nowhere;
use super::{ App , Apps };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner::{ LONGEST_APP_KEYS , read_id , read_sealed , read_sign_key };
use crate::wire::{ Call , Failure , Input , Site };

impl Apps {
	/// What an address belongs to, if it is that of an app.
	#[ must_use ]
	pub fn site_at( &self , address: &str ) -> Option<Site> {
		let all = self.all.read().expect( "nothing panics with this lock" );
		all.values().find( |app| app.address.as_deref() == Some( address ) )?.site()
	}

	/// What a shell has to know of an app with its own address to give a browser there
	/// the keys for it: which accounts the person has it with, and the collections that
	/// its pages list. For any other app there is nothing.
	pub( super ) fn way_in( &self , person: Uuid , app: &App ) -> Result<Vec<( &'static str , Json )>> {
		let Some( address ) = &app.address else { return Ok( Vec::new() ) };
		let names: BTreeSet<String> = app
			.pages
			.values()
			.filter_map( |page| self.pieces().by_id( *page ) )
			.flat_map( |page| page.collections.keys().cloned().collect::<Vec<_>>() )
			.collect();
		let mut accounts = BTreeMap::<Uuid , BTreeSet<Uuid>>::new();
		for member in self.accounts_for( person , app )? {
			// What was signed before a move or a merge opens with the keys of the account that it was then.
			let before = self.people.before( person , member.id )?;
			for ( account , instance ) in [ ( member.id , member.instance ) ].into_iter().chain( before ) {
				let Some( instance ) = self.people.instance( instance ) else { continue };
				let found = names.iter().filter_map( |name| instance.collections.find( name ) );
				accounts.entry( account ).or_default().extend( found.map( |found| found.id ) );
			}
		}
		let accounts = accounts.into_iter().map( |( id , collections )| {
			let collections = collections.into_iter().map( Json::from ).collect();
			Json::object( [ ( "id" , id.into() ) , ( "collections" , Json::List( collections ) ) ] )
		});
		Ok( vec![
			( "id" , app.id.into() ) ,
			( "address" , address.as_str().into() ) ,
			( "accounts" , Json::List( accounts.collect() ) ) ,
		])
	}

	/// Finds the app at an address, if the person may open it. An address without an app
	/// gets the same answer as an app of somebody else.
	fn app_for( &self , person: Uuid , address: &str ) -> Result<( Arc<App> , Site )> {
		let app = self.list().into_iter().find( |app| app.address.as_deref() == Some( address ) );
		let app = app.ok_or_else( nowhere )?;
		let site = app.site().ok_or_else( nowhere )?;
		if !self.may_open_any( person , &app )? {
			return Err( nowhere().into() );
		}
		Ok( ( app , site ) )
	}

	/// The name of the app at an address, if it is one of an app, and the picture of the icon that
	/// starts with a link there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn icon_at( &self , site: &Site , start: &str ) -> Result<( Option<String> , Option<Vec<u8>> )> {
		let name = site.app.and_then( |id| self.by_id( id ) ).map( |app| app.name.clone() );
		Ok( ( name , self.people.icon_of( start , site )? ) )
	}

	/// Lets a browser that asks at an app's own address in there. The shell goes to the
	/// address in the answer, and to no other.
	pub( super ) fn new_pass( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let sign = input.text( "sign" )?;
		if read_sign_key( sign ).is_none() {
			return Err( Failure::bad_input( "sign" , "This key is not good." ).into() );
		}
		let ( app , site ) = self.app_for( from.person , input.text( "address" )? )?;
		let mut answer = self.way_in( from.person , &app )?;
		answer.push( ( "name" , app.name.as_str().into() ) );
		answer.push( ( "pass" , self.people.new_pass( from , site , sign ).into() ) );
		Ok( Json::object( answer ) )
	}

	/// Makes a link that signs a browser in to one app only.
	pub( super ) fn new_app_link( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let ( _ , site ) = self.app_for( from.person , input.text( "address" )? )?;
		// At the address of an app it is for that one only.
		if call.site.of_app().is_some_and( |here| *here != site ) {
			return Err( nowhere().into() );
		}
		let docs = if input.value( "app_keys" ).is_some() {
			Some( ( read_id( input )? , read_sealed( input , "app_keys" , LONGEST_APP_KEYS )? ) )
		} else {
			None
		};
		Ok( self.people.new_app_link( from , site , docs )?.into() )
	}
}
