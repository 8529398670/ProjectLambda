//! What lambdas do: they begin an update, put things in and finish it.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::sync::atomic::Ordering;
use std::time::{ Duration , Instant };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::{ SignedDuration , Timestamp };

use super::kept::Writer;
use super::record::{ self , Change , Entry , Kept , OfApp , Public , Site , Update , What };
use super::{ LEFT_ALONE , MOST_WAITING , Sites , Version , lock , names };
use crate::disk::Stage;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::log;
use crate::room::{ Held , Share };
use crate::store::{ SITE_CHANGES , SITE_UPDATES , SITES , WriteTx };
use crate::wire::{ Call , Failure , Input , Reach };

/// How many files one request can put in or take out.
const AT_ONCE: usize = 500;
/// How many places for parts the pages of one request can have together. They are in memory until all
/// of it is saved.
const MOST_MARKS_AT_ONCE: usize = 100_000;
/// How many files, parts and redirects a site can have.
const MOST: usize = 20_000;
/// A page is read once for the marks of its parts, so it has to fit in the memory.
const LARGEST_PAGE: u64 = 16 * 1024 * 1024;
/// How many parts a page can have. The site server puts them in for each visitor.
const MOST_MARKS: usize = 1000;
/// How far ahead an update can be finished.
const FURTHEST: SignedDuration = SignedDuration::from_hours( 24 * 366 );
/// How many files one answer has.
const A_PAGE: usize = 1000;
/// How often one that waits looks whether its own call still goes on.
const PAUSE: Duration = Duration::from_millis( 500 );

/// Something that is put in, before it is in the database.
struct Coming {
	what: What ,
	unlisted: bool ,
	hash: String ,
	size: u64 ,
	marks: Vec<( u64 , u64 , String )> ,
	/// The file on the disk, which is not needed if the site has the same one already.
	file: Option<( Writer , Kept )> ,
	/// What came with the call itself.
	bytes: Option<Vec<u8>> ,
}

fn wrong( field: &str , message: &str ) -> anyhow::Error {
	Failure::bad_input( field , message ).into()
}

/// Where the parts of a page go.
fn marks_of( page: &[ u8 ] ) -> Result<Vec<( u64 , u64 , String )>> {
	let marks = names::marks( page );
	if marks.len() > MOST_MARKS {
		let message = format!( "A page can have {MOST_MARKS} parts at most." );
		return Err( wrong( "items" , &message ) );
	}
	Ok( marks )
}

fn no_update() -> Failure {
	Failure::not_found( "There is no such update. One that is left alone for 15 minutes is over." )
}

fn read_id( text: &str , field: &str ) -> Result<Uuid , Failure> {
	text.parse().map_err( |_| Failure::bad_input( field , &format!( "{field} must be a UUID." ) ) )
}

fn check_path( path: &str , field: &str ) -> Result<()> {
	names::check_path( path ).map_err( |what| wrong( field , &format!( "The path {path:?} {what}." ) ) )
}

fn text_of<'a>( item: &'a Object , name: &str ) -> Result<Option<&'a str>> {
	match item.get( name ) {
		None | Some( Json::Null ) => Ok( None ) ,
		Some( Json::Text( text ) ) => Ok( Some( text ) ) ,
		Some( _ ) => Err( wrong( "items" , &format!( "{name} must be a text." ) ) ) ,
	}
}

impl Sites {
	/// The site that a lambda may publish to right now.
	fn may_publish( &self , call: &Call , name: &str ) -> Result<( OfApp , Public )> {
		let reach: &Reach = call.reach()?;
		// Whoever sent a webhook is nobody that the host knows, and a link is no account.
		let is_somebody = reach.visit.is_none()
			&& reach.fetcher.is_none()
			&& reach.alone.is_none_or( |alone| !alone.is_hook );
		if reach.trial.is_some() {
			let message = "Nothing is published while a new version is checked.";
			return Err( Failure::not_possible( message ).into() );
		}
		let found = self.parts.apps.public_sites_of( reach.app )?.into_iter();
		let found = found.filter( |one| one.name == name ).find_map( |one| {
			let allowed = one.allowed.clone()?;
			let is_right = allowed.instance == reach.instance
				&& allowed.published_by.contains( &reach.piece );
			is_right.then_some( ( one , allowed ) )
		});
		match found {
			Some( found ) if is_somebody && self.parts.people.may_change( reach.account )? => {
				Ok( found )
			}
			_ => Err( Failure::not_a_publisher( name ).into() ) ,
		}
	}

	/// The update that a lambda names, which is still open.
	fn open_update( &self , call: &Call , input: &Input ) -> Result<( Uuid , Update , OfApp )> {
		let ( id , update , one ) = self.any_update( call , input )?;
		if update.at.is_some() {
			return Err( Failure::not_possible( "This update is finished already." ).into() );
		}
		Ok( ( id , update , one ) )
	}

	fn any_update( &self , call: &Call , input: &Input ) -> Result<( Uuid , Update , OfApp )> {
		let id = read_id( input.text( "update" )? , "update" )?;
		let update = self.database().view( |tx| record::update_at( tx , id ) )?;
		let update = update.filter( |update| {
			let is_over = update.at.is_none() && update.touched + LEFT_ALONE < Timestamp::now();
			call.reach().is_ok_and( |reach| reach.app == update.app ) && !is_over
		});
		let update = update.ok_or_else( no_update )?;
		let ( one , _ ) = self.may_publish( call , &update.name )?;
		Ok( ( id , update , one ) )
	}

	/// Begins an update, once the one before is over.
	pub( super ) fn begin( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( one , allowed ) = self.may_publish( call , input.text( "site" )? )?;
		let reach = call.reach()?;
		let mut replaces = Vec::new();
		for id in input.optional_texts( "replace" )?.unwrap_or_default() {
			replaces.push( read_id( &id , "replace" )? );
		}
		let ends = [ call.deadline , reach.run.as_ref().map( |run| run.ends ) ];
		let left = ends.into_iter().flatten().min().map_or( Duration::MAX , |ends| {
			Duration::try_from( ends.duration_since( Timestamp::now() ) ).unwrap_or_default()
		});
		let wait = Duration::from_secs( input.optional_number( "wait" )?.unwrap_or( 0 ) );
		let until = Instant::now() + wait.min( left ).min( crate::pieces::LONGEST_CALL );
		let id = Uuid::random();
		let mut changing = lock( &self.changing );
		let mut is_waiting = false;
		let made = loop {
			let now = Timestamp::now();
			let work = |tx: &WriteTx| {
				let place = one.place();
				let site = record::site_at( tx , &place )?;
				let site = match site {
					Some( site ) => site ,
					None => {
						let site = Site {
							id: Uuid::random() ,
							live: None ,
							newest: 0 ,
							problem: None ,
						};
						tx.put( SITES , &place , &site )?;
						site
					}
				};
				let all = record::updates( tx )?;
				let of_site: Vec<_> =
					all.iter().filter( |( _ , update )| update.site == site.id ).collect();
				if let Some( ( other , update ) ) = of_site.iter().find( |( _ , one )| one.at.is_none() )
				{
					let left = ( update.touched + LEFT_ALONE ).duration_since( now );
					if left.is_positive() {
						return Ok( Err( Duration::try_from( left )? ) );
					}
					record::drop_update( tx , *other )?;
				}
				if let Some( id ) =
					replaces.iter().find( |id| !of_site.iter().any( |( other , _ )| other == *id ) )
				{
					let message = format!( "No update {id} waits for its time." );
					return Err( Failure::not_found( &message ).into() );
				}
				let update = Update {
					site: site.id ,
					app: one.app ,
					name: one.name.clone() ,
					lambda: reach.name.clone() ,
					by: Some( reach.piece ) ,
					touched: now ,
					at: None ,
					replaces: replaces.clone() ,
				};
				tx.put( SITE_UPDATES , id.as_bytes() , &update )?;
				Ok( Ok( site.live ) )
			};
			let left = match self.database().update( work ) {
				Ok( Ok( live ) ) => break Ok( live ) ,
				Ok( Err( left ) ) => left ,
				Err( error ) => break Err( error ) ,
			};
			let now = Instant::now();
			if now >= until
				|| !is_waiting && self.waiting.load( Ordering::Relaxed ) >= MOST_WAITING
			{
				break Err( Failure::update_running( left ).into() );
			}
			if !is_waiting {
				is_waiting = true;
				self.waiting.fetch_add( 1 , Ordering::Relaxed );
				// It can take long, and is in nobody's way.
				call.seat.leave();
			}
			let pause = PAUSE.min( until - now );
			let ( again , _ ) = self
				.changed
				.wait_timeout( changing , pause )
				.unwrap_or_else( |broken| broken.into_inner() );
			changing = again;
			if reach.ending.hold().is_none() {
				break Err( Failure::key_expired().into() );
			}
		};
		if is_waiting {
			self.waiting.fetch_sub( 1 , Ordering::Relaxed );
		}
		drop( changing );
		let live = made?;
		Ok( Json::object( [
			( "update" , id.into() ) ,
			( "address" , allowed.address.into() ) ,
			( "live" , live.into() ) ,
		]))
	}

	/// Reads one thing that a lambda puts in. A file is on the disk after this, and a page in memory only
	/// while it is read for its marks.
	fn read_item( &self , call: &Call , item: &Json , left: &mut u64 ) -> Result<Coming> {
		let Json::Object( item ) = item else {
			return Err( wrong( "items" , "items must be a list of objects." ) );
		};
		let what = match ( text_of( item , "path" )? , text_of( item , "part" )? ) {
			( Some( path ) , None ) => {
				check_path( path , "items" )?;
				What::Path( path.to_owned() )
			}
			( None , Some( name ) ) if names::is_part( name ) => What::Part( name.to_owned() ) ,
			( None , Some( _ ) ) => {
				let message = "The name of a part can have only a-z, 0-9, - and _.";
				return Err( wrong( "items" , message ) );
			}
			_ => return Err( wrong( "items" , "Each item needs either path or part." ) ) ,
		};
		let unlisted = match item.get( "unlisted" ) {
			None | Some( Json::Null ) => false ,
			Some( Json::Bool( is ) ) => *is ,
			Some( _ ) => return Err( wrong( "items" , "unlisted must be true or false." ) ) ,
		};
		let is_page = matches!( &what , What::Path( path )
			if names::kind_of( path ).is_some_and( |kind| kind.starts_with( "text/html" ) ) );
		let given = [ text_of( item , "text" )? , text_of( item , "data" )? , text_of( item , "file" )? ];
		let bytes = match given {
			[ Some( text ) , None , None ] => text.as_bytes().to_vec() ,
			[ None , Some( data ) , None ] => {
				STANDARD.decode( data ).map_err( |_| wrong( "items" , "data must be in Base64." ) )?
			}
			[ None , None , Some( file ) ] => {
				let reader = self.parts.attached.reader( call , read_id( file , "items" )? )?;
				let size = reader.size();
				if is_page && size > LARGEST_PAGE {
					return Err( Failure::too_big( LARGEST_PAGE , size ).into() );
				}
				self.take_room( left , size )?;
				let mut held = Held::of( Share::Answers );
				if is_page && !held.grow_behind_others( usize::try_from( size )? ) {
					return Err( Failure::no_room().into() );
				}
				let ( mut writer , mut page ) = ( Writer::new( &self.parts.data_dir )? , Vec::new() );
				for number in 0..size.div_ceil( reader.piece().max( 1 ) ) {
					let piece = reader.read( number )?;
					writer.write_all( &piece )?;
					if is_page {
						page.extend_from_slice( &piece );
					}
				}
				let ( hash , kept ) = writer.end()?;
				let ( size , marks ) = ( kept.size , marks_of( &page )? );
				let file = Some( ( writer , kept ) );
				return Ok( Coming { what , unlisted , hash , size , marks , file , bytes: None } );
			}
			_ => return Err( wrong( "items" , "Each item needs one of text, data and file." ) ) ,
		};
		let size = bytes.len() as u64;
		if is_page && size > LARGEST_PAGE {
			return Err( Failure::too_big( LARGEST_PAGE , size ).into() );
		}
		let marks = if is_page { marks_of( &bytes )? } else { Vec::new() };
		Ok( Coming {
			what ,
			unlisted ,
			hash: crate::encryption::hash_piece( &bytes ) ,
			size ,
			marks ,
			file: None ,
			bytes: Some( bytes ) ,
		})
	}

	/// Counts what is written to the disk.
	fn take_room( &self , left: &mut u64 , size: u64 ) -> Result<()> {
		if size > *left {
			return Err( Failure::storage_full( self.parts.settings.size ).into() );
		}
		*left -= size;
		Ok( () )
	}

	pub( super ) fn put( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , update , _ ) = self.open_update( call , input )?;
		let items = input.optional_list( "items" )?.unwrap_or_default();
		if items.is_empty() || items.len() > AT_ONCE {
			return Err( wrong( "items" , &format!( "items must have 1 to {AT_ONCE} things." ) ) );
		}
		let mut left = self.database().view( |tx| self.room( tx , update.site ) )?;
		left = left.min( self.parts.space.left_in( Stage::Low )? );
		let ( mut coming , mut marks ) = ( Vec::new() , 0 );
		for item in items {
			let one = self.read_item( call , item , &mut left )?;
			marks += one.marks.len();
			if marks > MOST_MARKS_AT_ONCE {
				let message =
					"These pages have too many parts for one call. Send fewer at once.";
				return Err( wrong( "items" , message ) );
			}
			coming.push( one );
		}
		// From here on nobody takes a file away that is just needed again.
		let changing = lock( &self.changing );
		let known = self.database().view( |tx| {
			let known = |one: &Coming| Ok( record::kept( tx , update.site , &one.hash )?.is_some() );
			coming.iter().map( known ).collect::<Result<Vec<bool>>>()
		})?;
		let mut new = BTreeSet::new();
		for ( one , is_known ) in coming.iter_mut().zip( known ) {
			if is_known || !new.insert( one.hash.clone() ) {
				one.file = None;
			} else if let Some( bytes ) = one.bytes.take() {
				self.take_room( &mut left , one.size )?;
				let mut writer = Writer::new( &self.parts.data_dir )?;
				writer.write_all( &bytes )?;
				let ( _ , kept ) = writer.end()?;
				one.file = Some( ( writer , kept ) );
			}
		}
		if coming.iter().any( |one| one.file.is_some() ) {
			super::kept::settle( &self.parts.data_dir )?;
		}
		self.change( call , id , |tx , update| {
			for one in &coming {
				if let Some( ( _ , kept ) ) = &one.file {
					record::keep( tx , update.site , &one.hash , kept )?;
				}
				let ( hash , size ) = ( one.hash.clone() , one.size );
				let change = match &one.what {
					What::Part( _ ) => Change::Part( hash , size ) ,
					What::Path( _ ) => {
						let ( marks , unlisted ) = ( one.marks.clone() , one.unlisted );
						Change::File( Entry { hash , size , marks , unlisted } )
					}
				};
				put_change( tx , ( id , update ) , &one.what , &change )?;
			}
			Ok( () )
		})?;
		for ( writer , _ ) in coming.into_iter().filter_map( |one| one.file ) {
			writer.keep();
		}
		drop( changing );
		Ok( Json::object( [ ( "put" , ( items.len() as u64 ).into() ) ] ) )
	}

	/// Saves something about an update that is still open, unless the call has ended.
	fn change(
		&self ,
		call: &Call ,
		id: Uuid ,
		work: impl FnOnce( &WriteTx , &Update ) -> Result<()> ,
	) -> Result<()> {
		let _hold = call.reach()?.ending.hold().ok_or_else( Failure::key_expired )?;
		self.database().update( |tx| {
			let now = record::update_at( tx , id )?.filter( |update| update.at.is_none() );
			let mut update = now.ok_or_else( no_update )?;
			work( tx , &update )?;
			update.touched = Timestamp::now();
			tx.put( SITE_UPDATES , id.as_bytes() , &update )
		})
	}

	pub( super ) fn redirect( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , .. ) = self.open_update( call , input )?;
		let ( from , to ) = ( input.text( "from" )? , input.text( "to" )? );
		let from = from.trim_matches( '/' );
		check_path( from , "from" )?;
		if !names::is_target( to ) {
			let message = "to must be a path of the site, such as /new, or begin with https://.";
			return Err( wrong( "to" , message ) );
		}
		let _changing = lock( &self.changing );
		let what = What::Path( from.to_owned() );
		self.change( call , id , |tx , update| {
			put_change( tx , ( id , update ) , &what , &Change::Redirect( to.to_owned() ) )
		})?;
		Ok( Json::Null )
	}

	pub( super ) fn remove( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , .. ) = self.open_update( call , input )?;
		let mut all = Vec::new();
		for path in input.optional_texts( "paths" )?.unwrap_or_default() {
			check_path( &path , "paths" )?;
			all.push( What::Path( path ) );
		}
		all.extend(
			input.optional_texts( "parts" )?.unwrap_or_default().into_iter().map( What::Part ) ,
		);
		if all.is_empty() || all.len() > AT_ONCE {
			let message = format!( "paths and parts must have 1 to {AT_ONCE} names together." );
			return Err( wrong( "paths" , &message ) );
		}
		let _changing = lock( &self.changing );
		self.change( call , id , |tx , update| {
			for what in &all {
				put_change( tx , ( id , update ) , what , &Change::Gone )?;
			}
			Ok( () )
		})?;
		Ok( Json::Null )
	}

	/// Puts the changes of an update into what is live, and says what is wrong with that.
	fn build( &self , tx: &WriteTx , site: &Site , id: Uuid ) -> Result<( record::Manifest , u64 )> {
		let changes = record::changes( tx , id )?;
		let ( mut manifest , count ) = ( record::live( tx , site )? , changes.len() as u64 );
		for change in changes {
			manifest.take( change );
		}
		if let Some( ( path , part ) ) = manifest.missing() {
			let message = format!( "The page {path} needs the part {part}, which is not there." );
			return Err( Failure::bad_input( "update" , &message ).into() );
		}
		if manifest.files.len() + manifest.parts.len() + manifest.redirects.len() > MOST {
			return Err( Failure::too_big( MOST as u64 , manifest.files.len() as u64 ).into() );
		}
		let size = manifest.size();
		if size > self.parts.settings.size {
			return Err( Failure::too_big( self.parts.settings.size , size ).into() );
		}
		Ok( ( manifest , count ) )
	}

	/// Makes an update the live version.
	fn apply( &self , tx: &WriteTx , id: Uuid , update: &Update ) -> Result<u64> {
		let place = record::place_of( update.app , &update.name );
		let mut site = record::site_at( tx , &place )?.ok_or_else( no_update )?;
		let ( manifest , changed ) = self.build( tx , &site , id )?;
		let version = Version {
			made: Timestamp::now() ,
			lambda: Some( update.lambda.clone() ) ,
			same_as: None ,
			files: 0 ,
			changed ,
		};
		record::drop_update( tx , id )?;
		self.go_live( tx , &place , &mut site , ( version , &manifest ) )
	}

	/// The same for one that waited for its time. If it does not fit any more, the screen says so.
	pub( super ) fn apply_waiting( &self , tx: &WriteTx , id: Uuid , update: &Update ) -> Result<()> {
		let place = record::place_of( update.app , &update.name );
		let Some( mut site ) = record::site_at( tx , &place )? else {
			return record::drop_update( tx , id );
		};
		let sites = self.parts.apps.public_sites_of( update.app )?.into_iter();
		let mut allowed =
			sites.filter( |one| one.name == update.name ).filter_map( |one| one.allowed );
		let is_right =
			allowed.any( |allowed| update.by.is_none_or( |by| allowed.published_by.contains( &by ) ) );
		let problem = match self.build( tx , &site , id ) {
			_ if !is_right => {
				"The lambda that made it may not publish here any more.".to_owned()
			}
			Ok( _ ) => return self.apply( tx , id , update ).map( drop ) ,
			Err( error ) => error.downcast::<Failure>()?.message ,
		};
		log!( "[sites] an update of {} did not go live: {problem}" , update.name );
		site.problem = Some( problem );
		tx.put( SITES , &place , &site )?;
		record::drop_update( tx , id )
	}

	pub( super ) fn finish( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , _ , one ) = self.open_update( call , input )?;
		let now = Timestamp::now();
		let at = match input.optional_text( "at" )? {
			None => None ,
			Some( text ) => {
				let at: Timestamp = text.parse().map_err( |_| {
					wrong( "at" , "at must be a time such as 2027-01-31T09:00:00Z." )
				})?;
				if at > now + FURTHEST {
					return Err( wrong( "at" , "at can be a year from now at most." ) );
				}
				Some( at ).filter( |at| *at > now )
			}
		};
		let changing = lock( &self.changing );
		let hold = call.reach()?.ending.hold().ok_or_else( Failure::key_expired )?;
		let version = self.database().update( |tx| {
			let open = record::update_at( tx , id )?.filter( |update| update.at.is_none() );
			let mut update = open.ok_or_else( no_update )?;
			for what in record::changed( tx , id )? {
				check_waiting( tx , ( id , &update ) , &what )?;
			}
			for other in std::mem::take( &mut update.replaces ) {
				// It can have gone live meanwhile.
				if record::update_at( tx , other )?.is_some_and( |other| other.site == update.site )
				{
					record::drop_update( tx , other )?;
				}
			}
			let Some( at ) = at else { return Ok( Some( self.apply( tx , id , &update )? ) ) };
			let site = record::site_at( tx , &one.place() )?.ok_or_else( no_update )?;
			self.build( tx , &site , id )?;
			update.at = Some( at );
			tx.put( SITE_UPDATES , id.as_bytes() , &update )?;
			Ok( None )
		})?;
		drop( hold );
		self.changed.notify_all();
		drop( changing );
		let is_visible = version.is_some() && self.put_live( Some( &one.place() ) )?;
		Ok( Json::object( [
			( "version" , version.into() ) ,
			( "at" , at.into() ) ,
			( "is_visible" , is_visible.into() ) ,
		]))
	}

	/// Ends an update, also one that waits for its time.
	pub( super ) fn cancel( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , _ , _ ) = self.any_update( call , input )?;
		let changing = lock( &self.changing );
		self.database().update( |tx| {
			let ending = call.reach().map( |reach| reach.ending.clone() ).unwrap_or_default();
			let _going = ending.hold().ok_or_else( Failure::key_expired )?;
			record::drop_update( tx , id )
		})?;
		self.changed.notify_all();
		drop( changing );
		Ok( Json::Null )
	}

	/// What a site has now, and what waits.
	pub( super ) fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( one , allowed ) = self.may_publish( call , input.text( "site" )? )?;
		let prefix = input.optional_text( "prefix" )?.unwrap_or_default();
		let after = input.optional_text( "after" )?;
		self.database().view( |tx| {
			let site = record::site_at( tx , &one.place() )?;
			let live = match &site {
				Some( site ) => record::live( tx , site )? ,
				None => record::Manifest::default() ,
			};
			let mut files = live.files.iter().filter( |( path , _ )| {
				path.starts_with( prefix ) && after.is_none_or( |after| path.as_str() > after )
			});
			let items: Vec<_> = files.by_ref().take( A_PAGE ).collect();
			let next = files.next().and( items.last() ).map( |( path , _ )| path.as_str() );
			let items = items.iter().map( |( path , entry )| {
				Json::object( [
					( "path" , path.as_str().into() ) ,
					( "size" , entry.size.into() ) ,
					( "unlisted" , entry.unlisted.into() ) ,
				])
			});
			let mut waiting = Vec::new();
			for ( id , update ) in record::updates( tx )? {
				if let Some( at ) = update.at
					&& Some( update.site ) == site.as_ref().map( |site| site.id )
				{
					let changes = record::changed( tx , id )?;
					let named = |is_path: bool| {
						let of_kind = changes
							.iter()
							.filter( |one| matches!( one , What::Path( _ ) ) == is_path );
						of_kind.map( |one| one.name().to_owned() ).collect::<Vec<_>>()
					};
					waiting.push( Json::object( [
						( "update" , id.into() ) ,
						( "at" , at.into() ) ,
						( "paths" , named( true ).into() ) ,
						( "parts" , named( false ).into() ) ,
					]));
				}
			}
			let redirects =
				live.redirects.iter().map( |( from , to )| ( from.clone() , to.as_str().into() ) );
			Ok( Json::object( [
				( "address" , allowed.address.as_str().into() ) ,
				( "live" , site.and_then( |site| site.live ).into() ) ,
				( "items" , Json::List( items.collect() ) ) ,
				( "next" , next.into() ) ,
				( "parts" , live.parts.keys().cloned().collect::<Vec<_>>().into() ) ,
				( "redirects" , Json::Object( redirects.collect() ) ) ,
				( "waiting" , Json::List( waiting ) ) ,
			]))
		})
	}

	/// Takes files out of the older versions, so that going back does not bring them back.
	pub( super ) fn forget( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( one , _ ) = self.may_publish( call , input.text( "site" )? )?;
		let paths = input.optional_texts( "paths" )?.unwrap_or_default();
		if paths.is_empty() || paths.len() > AT_ONCE {
			return Err( wrong( "paths" , &format!( "paths must have 1 to {AT_ONCE} paths." ) ) );
		}
		let _changing = lock( &self.changing );
		let _hold = call.reach()?.ending.hold().ok_or_else( Failure::key_expired )?;
		let count = self.database().update( |tx| {
			let Some( site ) = record::site_at( tx , &one.place() )? else { return Ok( 0 ) };
			let live = record::live( tx , &site )?;
			if let Some( path ) = paths.iter().find( |path| live.files.contains_key( *path ) ) {
				let message =
					format!( "Everybody can see {path}. Remove it with an update first." );
				return Err( Failure::not_possible( &message ).into() );
			}
			let mut count = 0_u64;
			for ( number , version ) in record::versions( tx , site.id )? {
				let Some( mut manifest ) = record::manifest( tx , site.id , number )? else {
					continue;
				};
				let before = manifest.files.len();
				manifest.files.retain( |path , _| !paths.contains( path ) );
				if manifest.files.len() < before {
					count += 1;
					let version = Version { files: manifest.files.len() as u64 , ..version };
					record::put_version( tx , site.id , number , ( &version , &manifest ) )?;
				}
			}
			// The bytes go too, not only the names.
			record::forget_unused( tx , site.id )?;
			Ok( count )
		})?;
		let known = self.database().view( record::all_kept )?;
		super::kept::sweep( &self.parts.data_dir , &known , false )?;
		Ok( Json::object( [ ( "versions" , count.into() ) ] ) )
	}
}

/// Refuses what an update that waits for its time changes too, or an old page would land on top of
/// a newer one.
fn check_waiting( tx: &WriteTx , ( id , update ): ( Uuid , &Update ) , what: &What ) -> Result<()> {
	for ( other , waiting ) in record::updates( tx )? {
		let counts = other != id
			&& waiting.site == update.site
			&& waiting.at.is_some()
			&& !update.replaces.contains( &other );
		if counts && record::has_change( tx , other , what )? {
			return Err( Failure::update_waits( other , what.name() ).into() );
		}
	}
	Ok( () )
}

fn put_change( tx: &WriteTx , update: ( Uuid , &Update ) , what: &What , change: &Change ) -> Result<()> {
	check_waiting( tx , update , what )?;
	tx.replace( SITE_CHANGES , &what.place( update.0 ) , change )
}
