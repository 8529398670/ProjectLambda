//! Lines on the disk. A few of one page or lambda are always one record. Past a limit, the
//! oldest go.

use std::collections::{ HashMap , VecDeque };
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;

use super::{ Line , Source };
use crate::config::LogLimits;
use crate::encryption::Uuid;
use crate::store::{ Database , LINES , LOG_SIZES , WriteTx };

/// About how large a record is, in bytes.
const RECORD: usize = 64 * 1024;

/// How many records are read at once.
const AT_ONCE: usize = 50;

/// What a record takes on the disk besides its lines, in bytes.
const AROUND: u64 = 200;

const A_DAY: i64 = 24 * 60 * 60 * 1000;

/// How long the lines of something stay that is not there any more.
const USUAL: Duration = Duration::from_secs( 30 * 24 * 60 * 60 );

pub( super ) struct Store {
	database: Database ,
	limits: LogLimits ,
	keep: HashMap<Uuid , Duration> ,
	/// How much all of them take, in bytes.
	size: u64 ,
	/// So that no two records have the same place.
	newest: u32 ,
}

/// The lines of one page or lambda on one day.
#[ derive( Clone , Copy ) ]
struct Day {
	number: u32 ,
	source: Source ,
}

impl Day {
	/// Where its records are.
	fn prefix( self ) -> Vec<u8> {
		let Source { instance , piece } = self.source;
		[ instance.as_bytes() , piece.as_bytes() , &self.number.to_be_bytes() ].concat()
	}

	/// Where its size is. The oldest day comes first.
	fn place( self ) -> Vec<u8> {
		let Source { instance , piece } = self.source;
		[ &self.number.to_be_bytes()[ .. ] , instance.as_bytes() , piece.as_bytes() ].concat()
	}

	fn read( place: &[ u8 ] ) -> Result<Self> {
		let wrong = "the place of the size of a log";
		let ( number , rest ) = place.split_first_chunk::<4>().context( wrong )?;
		let ( instance , piece ) = rest.split_at_checked( 16 ).context( wrong )?;
		let source =
			Source { instance: Uuid::from_slice( instance )? , piece: Uuid::from_slice( piece )? };
		Ok( Self { number: u32::from_be_bytes( *number ) , source } )
	}
}

impl Store {
	pub fn open(
		database: Database ,
		limits: LogLimits ,
		keep: HashMap<Uuid , Duration> ,
	) -> Result<Self> {
		let sizes = database.view( |tx| tx.all::<u64>( LOG_SIZES ) )?;
		let size = sizes.iter().map( |( _ , size )| size ).sum();
		Ok( Self { database , limits , keep , size , newest: 0 } )
	}

	/// Says how long the lines of each page and lambda stay from now on.
	pub fn set_keep( &mut self , keep: HashMap<Uuid , Duration> ) {
		self.keep = keep;
	}

	pub fn save( &mut self , all: Vec<( Source , Vec<Line> )> ) -> Result<()> {
		let now = Timestamp::now().as_millisecond();
		let number = day_of( now );
		let ( limits , mut size , mut newest ) = ( self.limits , self.size , self.newest );
		self.database.update( |tx| {
			for ( source , lines ) in all {
				let day = Day { number , source };
				let mut own = tx.get::<u64>( LOG_SIZES , &day.place() )?.unwrap_or( 0 );
				for few in split( lines ) {
					newest = newest.wrapping_add( 1 );
					let place = [ &day.prefix()[ .. ] , &now.to_be_bytes() , &newest.to_be_bytes() ]
						.concat();
					tx.put( LINES , &place , &few )?;
					own += size_of( &few )?;
					size += size_of( &few )?;
				}
				while own > limits.a_day {
					let gone = drop_first( tx , day )?;
					if gone == 0 {
						break;
					}
					own = own.saturating_sub( gone );
					size = size.saturating_sub( gone );
				}
				tx.put( LOG_SIZES , &day.place() , &own )?;
			}
			while size > limits.all {
				let Some( ( day , own ) ) = oldest( tx )? else { break };
				let gone = drop_first( tx , day )?;
				if gone == 0 || gone >= own {
					tx.delete( LOG_SIZES , &day.place() )?;
				} else {
					tx.put( LOG_SIZES , &day.place() , &( own - gone ) )?;
				}
				size = size.saturating_sub( gone );
			}
			Ok( () )
		} )?;
		( self.size , self.newest ) = ( size , newest );
		Ok( () )
	}

	/// Gives the lines of one request, as [`super::Logs::of_request`] does.
	pub fn of_request(
		&self ,
		source: Source ,
		request: Uuid ,
		since: i64 ,
		most: usize ,
	) -> Result<( bool , Vec<Line> )> {
		let mut found = VecDeque::new();
		let mut is_cut = false;
		for number in day_of( since )..=day_of( Timestamp::now().as_millisecond() ) {
			let ( prefix , mut after ) = ( Day { number , source }.prefix() , None::<Vec<u8>> );
			loop {
				// One day can have a lot, so not all of it is in memory at once.
				let part = self.database.view( |tx| {
					tx.list::<Vec<Line>>( LINES , &prefix , after.as_deref() , AT_ONCE )
				} )?;
				let is_end = part.len() < AT_ONCE;
				for ( place , few ) in part {
					found.extend( few.into_iter().filter( |line| line.request == request ) );
					after = Some( place );
				}
				let more = found.len().saturating_sub( most );
				drop( found.drain( ..more ) );
				is_cut |= more > 0;
				if is_end {
					break;
				}
			}
		}
		Ok( ( is_cut , found.into() ) )
	}

	/// Removes what was kept for long enough.
	pub fn drop_old( &mut self , now: Timestamp ) -> Result<()> {
		let sizes = self.database.view( |tx| tx.all::<u64>( LOG_SIZES ) )?;
		for ( place , size ) in sizes {
			let day = Day::read( &place )?;
			let keep = self.keep.get( &day.source.piece ).copied().unwrap_or( USUAL );
			let keep = i64::try_from( keep.as_millis() ).unwrap_or( i64::MAX );
			if day.number >= day_of( now.as_millisecond().saturating_sub( keep ) ) {
				continue;
			}
			self.database.update( |tx| {
				while drop_first( tx , day )? > 0 {}
				tx.delete( LOG_SIZES , &place )
			} )?;
			self.size = self.size.saturating_sub( size );
		}
		Ok( () )
	}

	#[ cfg( test ) ]
	pub fn size( &self ) -> u64 {
		self.size
	}

	/// Every line, for tests.
	#[ cfg( test ) ]
	pub fn all( &self ) -> Vec<( Source , Line )> {
		let records = self.database.view( |tx| tx.all::<Vec<Line>>( LINES ) ).unwrap();
		let lines = records.into_iter().flat_map( |( place , few )| {
			let id = |at: usize| Uuid::from_slice( &place[ at..at + 16 ] ).unwrap();
			let source = Source { instance: id( 0 ) , piece: id( 16 ) };
			few.into_iter().map( move |line| ( source , line ) )
		} );
		lines.collect()
	}
}

/// Makes records that are not too large.
fn split( lines: Vec<Line> ) -> Vec<Vec<Line>> {
	let mut all: Vec<Vec<Line>> = Vec::new();
	let mut size = usize::MAX;
	for line in lines {
		if size > RECORD {
			all.push( Vec::new() );
			size = 0;
		}
		size += line.size();
		if let Some( last ) = all.last_mut() {
			last.push( line );
		}
	}
	all
}

fn size_of( few: &[ Line ] ) -> Result<u64> {
	Ok( serde_json::to_vec( few )?.len() as u64 + AROUND )
}

fn day_of( time: i64 ) -> u32 {
	u32::try_from( time.max( 0 ) / A_DAY ).unwrap_or( u32::MAX )
}

/// Removes the oldest record of a day, and says how large it was, or 0 if there was none.
fn drop_first( tx: &WriteTx , day: Day ) -> Result<u64> {
	let Some( ( place , few ) ) = tx.list::<Vec<Line>>( LINES , &day.prefix() , None , 1 )?.pop() else {
		return Ok( 0 );
	};
	tx.delete( LINES , &place )?;
	size_of( &few )
}

/// Finds whose record is the oldest, and how much they have on that day.
fn oldest( tx: &WriteTx ) -> Result<Option<( Day , u64 )>> {
	let Some( ( first , _ ) ) = tx.list::<u64>( LOG_SIZES , &[] , None , 1 )?.pop() else {
		return Ok( None );
	};
	let mut found: Option<( Vec<u8> , Day , u64 )> = None;
	for ( place , size ) in tx.list::<u64>( LOG_SIZES , &first[ ..4 ] , None , usize::MAX )? {
		let day = Day::read( &place )?;
		let prefix = day.prefix();
		let record = tx.list::<Vec<Line>>( LINES , &prefix , None , 1 )?.pop();
		let time = record.map( |( place , _ )| place[ prefix.len().. ].to_vec() ).unwrap_or_default();
		if found.as_ref().is_none_or( |( other , .. )| time < *other ) {
			found = Some( ( time , day , size ) );
		}
	}
	Ok( found.map( |( _ , day , size )| ( day , size ) ) )
}
