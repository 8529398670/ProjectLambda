//! The jobs of one person in all their instances, for the Jobs screen. The shell can see all of
//! them, whichever page asked for them.

use std::cmp::Reverse;
use std::sync::Arc;

use anyhow::Result;

use super::record::{ Place , Record , find_record };
use super::{ Jobs , LARGEST_PART , USUAL_PART };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::people::Instance;
use crate::store::JOBS;
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

impl Jobs {
	/// Adds the verbs for the shell.
	pub( super ) fn register_own( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Arc<Jobs> , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 4 ] = [
			( "jobs.cancel" , true , |jobs , call , input| {
				let ( instance , id , _ ) = jobs.find_own( call , input , "id" )?;
				jobs.cancel_job( &instance , id )
			}) ,
			( "jobs.list" , false , Self::list_own ) ,
			( "jobs.log" , false , |jobs , call , input| {
				let ( instance , id , record ) = jobs.find_own( call , input , "id" )?;
				jobs.log_of( &instance , id , &record )
			}) ,
			( "jobs.result" , false , |jobs , call , input| {
				let ( instance , id , record ) = jobs.find_own( call , input , "id" )?;
				jobs.result_of( call , &instance , id , &record )
			}) ,
		];
		for ( name , changes , run ) in verbs {
			let jobs = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &jobs , call , input ) );
		}
	}

	/// How many run and how many wait.
	#[ must_use ]
	pub fn counts( &self ) -> ( usize , usize ) {
		let queue = self.lock();
		( queue.running.len() , queue.waiting.len() )
	}

	/// The accounts of whoever is signed in.
	fn accounts( &self , call: &Call ) -> Result<Vec<( Arc<Instance> , Uuid )>> {
		let person = call.signed_in()?.person;
		let all = self.people.accounts_of( person )?.into_iter();
		Ok( all
			.filter_map( |member| Some( ( self.people.instance( member.instance )? , member.id ) ) )
			.collect() )
	}

	fn find_own(
		&self ,
		call: &Call ,
		input: &Input ,
		field: &str ,
	) -> Result<( Arc<Instance> , Uuid , Record )> {
		let id: Uuid = input.text( field )?.parse().map_err( |_| Failure::no_job() )?;
		for ( instance , account ) in self.accounts( call )? {
			let record = instance.database.view( |tx| find_record( tx , id ) )?;
			if let Some( record ) = record.filter( |record| record.account == account ) {
				return Ok( ( instance , id , record ) );
			}
		}
		Err( Failure::no_job().into() )
	}

	fn list_own( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL_PART );
		if !( 1..=LARGEST_PART ).contains( &limit ) {
			let message = format!( "limit can be 1 to {LARGEST_PART}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let limit = usize::try_from( limit )?;
		// The last one that the caller has.
		let after = match input.optional_text( "cursor" )?.filter( |text| !text.is_empty() ) {
			None => None ,
			Some( _ ) => {
				let ( _ , id , record ) = self.find_own( call , input , "cursor" )?;
				Some( ( id , record ) )
			}
		};
		let mut found = Vec::new();
		let only = input.optional_text( "account" )?;
		let is_meant = |id: Uuid| only.is_none_or( |only| only == id.to_string() );
		for ( instance , account ) in self.accounts( call )?.into_iter().filter( |one| is_meant( one.1 ) )
		{
			let after = after.as_ref().map( |( id , record )| {
				Place::new( *id , &Record { account , ..record.clone() } ).bytes()
			});
			let part = instance.database.view( |tx| {
				tx.list::<Record>( JOBS , account.as_bytes() , after.as_deref() , limit + 1 )
			})?;
			for ( place , record ) in part {
				found.push( ( Place::job_in( &place )? , record , Arc::clone( &instance ) ) );
			}
		}
		// As exact as the places are, or a part would leave some out.
		found.sort_by_key( |( id , record , _ )| {
			( Reverse( record.created_at.as_millisecond() ) , record.account , *id )
		});
		let has_more = found.len() > limit;
		found.truncate( limit );
		let next = found.last().filter( |_| has_more ).map( |( id , .. )| id.to_string() );
		let items = found.iter().map( |( id , record , instance )| {
			let Json::Object( mut shown ) = self.describe( *id , record ) else { return Json::Null };
			shown.insert( "page".to_owned() , record.from.name.as_str().into() );
			shown.insert( "instance".to_owned() , instance.to_json() );
			shown.insert( "account".to_owned() , record.account.into() );
			Json::Object( shown )
		});
		Ok( Json::object( [
			( "items" , Json::List( items.collect() ) ) ,
			( "next" , next.unwrap_or_default().into() ) ,
		]))
	}
}
