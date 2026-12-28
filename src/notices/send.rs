//! `notices.send`: what an app tells somebody.

use std::collections::{ BTreeSet , VecDeque };
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;

use super::{ Notice , Notices , Urgency , Way , leave , lock };
use crate::docs::open_place;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::live::Place;
use crate::people::Instance;
use crate::wire::{ Call , Failure , Input , Reach };

const HOUR: Duration = Duration::from_secs( 60 * 60 );
/// How many more than go out one app can put into the list of a person in an hour.
const ALSO_LISTED: usize = 10;

/// In characters. What a sender cannot take of it is cut for that one.
const LONGEST_TITLE: usize = 250;
const LONGEST_TEXT: usize = 20_000;
const LONGEST_LINK: usize = 300;
const LONGEST_TAG: usize = 200;
/// How many accounts and groups one can be for.
const MOST_TO: usize = 100;

fn read_text<'a>( input: &'a Input , name: &str , most: usize ) -> Result<&'a str , Failure> {
	let text = input.optional_text( name )?.unwrap_or_default();
	if text.chars().count() > most {
		let message = format!( "{name} can have {most} characters." );
		return Err( Failure::bad_input( name , &message ) );
	}
	Ok( text )
}

/// Reads a view of the app, as the address of a page has it.
fn read_link( input: &Input ) -> Result<String , Failure> {
	let link = read_text( input , "link" , LONGEST_LINK )?;
	let good = |byte: u8| byte.is_ascii_graphic() && !b"?#%\\\"<>".contains( &byte );
	let is_good = link.is_empty()
		|| link.starts_with( '/' )
			&& !link.starts_with( "/~" )
			&& !link.starts_with( "/_host" )
			&& !link.contains( "//" )
			&& !link.split( '/' ).any( |part| part == "." || part == ".." )
			&& link.bytes().all( good );
	if !is_good {
		let message = "link must be a view of this app that starts with a /, such as /card/k7.";
		return Err( Failure::bad_input( "link" , message ) );
	}
	Ok( link.to_owned() )
}

fn read_notice( input: &Input , reach: &Reach , now: Timestamp ) -> Result<Notice , Failure> {
	let title = read_text( input , "title" , LONGEST_TITLE )?.trim();
	let text = read_text( input , "text" , LONGEST_TEXT )?.trim();
	if title.is_empty() && text.is_empty() {
		return Err( Failure::bad_input( "title" , "It needs a title or a text." ) );
	}
	let urgency = match input.optional_text( "urgency" )? {
		None => Urgency::Normal ,
		Some( name ) => Urgency::read( name ).ok_or_else( || {
			Failure::bad_input( "urgency" , "urgency can be low, normal or high." )
		})? ,
	};
	let until = input.optional_text( "until" )?.map( str::parse::<Timestamp> ).transpose();
	let wrong =
		|_| Failure::bad_input( "until" , "until must be a time such as 2027-01-31T09:00:00Z." );
	let tag = read_text( input , "tag" , LONGEST_TAG )?;
	Ok( Notice {
		app: Some( reach.app ) ,
		title: title.to_owned() ,
		text: text.to_owned() ,
		link: read_link( input )? ,
		urgency ,
		tag: Some( tag.to_owned() ).filter( |tag| !tag.is_empty() ) ,
		at: now ,
		until: until.map_err( wrong )? ,
		..Notice::default()
	})
}

/// Sent lately by one app to one person.
pub( super ) type Sent = VecDeque<Instant>;

impl Notices {
	pub( super ) fn send( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance =
			self.parts.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let now = Timestamp::now();
		let notice = read_notice( input , reach , now )?;
		let place = self.place_of_doc( reach , &instance , input )?;
		let who = self.accounts_named( reach , &instance , input )?;
		// A check of a new version does nothing real.
		let mut goes_to = BTreeSet::new();
		if reach.trial.is_none() && notice.until.is_none_or( |until| until > now ) {
			for account in who {
				if self.may_get( reach , &instance , account , place.as_ref() )? {
					goes_to.extend( self.send_to( account , &notice )? );
				}
			}
			if let Some( run ) = &reach.run {
				run.outside.mark();
			}
			self.wake();
		}
		// It never says who was left out.
		Ok( Json::object( [ ( "senders" , goes_to.into_iter().collect::<Vec<_>>().into() ) ] ) )
	}

	fn send_to( &self , account: Uuid , notice: &Notice ) -> Result<BTreeSet<String>> {
		let database = self.database();
		let people = &self.parts.people;
		let Some( person ) = database.view( |tx| people.who_hears( tx , account ) )? else {
			return Ok( BTreeSet::new() );
		};
		let Some( app ) = notice.app else { return Ok( BTreeSet::new() ) };
		let is_too_many = self.count_sent( app , person )?;
		let notice = Notice { account: Some( account ) , ..notice.clone() };
		database.update( |tx| {
			let is_looking =
				self.is_looking( person , app ) && !super::choices_of( tx , person )?.also_looking;
			leave( tx , person , &notice , Way { only_list: is_too_many || is_looking , except: &[] } )
		})
	}

	/// Counts one more of an app for a person, and says whether it only goes into the list.
	fn count_sent( &self , app: Uuid , person: Uuid ) -> Result<bool , Failure> {
		let most = usize::try_from( self.parts.settings.from_one_app ).unwrap_or( usize::MAX );
		let now = Instant::now();
		let mut all = lock( &self.sent );
		all.retain( |_ , sent| sent.back().is_some_and( |last| now.duration_since( *last ) < HOUR ) );
		let sent = all.entry( ( app , person ) ).or_default();
		while let Some( first ) = sent.front().filter( |first| now.duration_since( **first ) >= HOUR ) {
			let _ = first;
			sent.pop_front();
		}
		if sent.len() >= most.saturating_mul( ALSO_LISTED ) {
			let wait = sent
				.front()
				.map_or( HOUR , |first| HOUR.saturating_sub( now.duration_since( *first ) ) );
			return Err( Failure::too_many_requests( wait ) );
		}
		sent.push_back( now );
		Ok( sent.len() > most )
	}

	/// The doc that it is about, if the caller can read it.
	fn place_of_doc(
		&self ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Option<Place>> {
		let Some( Json::Object( doc ) ) = input.value( "doc" ) else {
			if input.value( "doc" ).is_some() {
				let message = "doc must be an object with collection and id.";
				return Err( Failure::bad_input( "doc" , message ).into() );
			}
			return Ok( None );
		};
		let mut named = doc.clone();
		let id = named.remove( "id" ).unwrap_or( Json::Null );
		named.insert( "doc".to_owned() , id );
		let ( collection , doc ) =
			self.parts.docs.find_open( reach , instance , &Input::from( named ) )?;
		Ok( Some( Place::Doc { collection , doc } ) )
	}

	/// The accounts that `to` names, with those of its groups.
	fn accounts_named(
		&self ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<BTreeSet<Uuid>> {
		let named = match input.value( "to" ) {
			None => vec![ "me".to_owned() ] ,
			Some( Json::Text( one ) ) => vec![ one.clone() ] ,
			Some( _ ) => input.optional_texts( "to" )?.unwrap_or_default() ,
		};
		if named.len() > MOST_TO {
			let message = format!( "to can name {MOST_TO} people and groups." );
			return Err( Failure::bad_input( "to" , &message ).into() );
		}
		let mut who = BTreeSet::new();
		for one in named {
			if one == "me" {
				who.insert( reach.account );
				continue;
			}
			let wrong =
				|_| Failure::bad_input( "to" , "to must be me, or the IDs of people and groups." );
			let id: Uuid = one.parse().map_err( wrong )?;
			// Nobody learns of a group that they are not in, and one that is gone has nobody.
			if open_place( reach , instance , &Place::Group( id ) )?.is_some() {
				let found = instance.database.view( |tx| lists::find( tx , id ) )?;
				who.extend( found.iter().flat_map( |( _ , list )| list.accounts() ) );
			} else {
				who.insert( id );
			}
		}
		Ok( who )
	}

	/// Whether an account gets something from this app about this doc.
	fn may_get(
		&self ,
		reach: &Reach ,
		instance: &Instance ,
		account: Uuid ,
		place: Option<&Place> ,
	) -> Result<bool> {
		let people = &self.parts.people;
		let is_here = self.database().view( |tx| people.who_hears( tx , account ) )?.is_some();
		if !is_here
			|| people.member_in( account )?.instance != instance.id
			|| !self.may_see( reach.app , account )?
		{
			return Ok( false );
		}
		let Some( place ) = place else { return Ok( true ) };
		Ok( open_place( &Reach::of_host( instance.id , account ) , instance , place )?.is_some() )
	}
}
