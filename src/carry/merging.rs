//! What a doc is after both sides of a mirror changed it. `shell/js/merging.js` has the same rules
//! for docs that the host cannot open, and `tests/alike/merging.json` checks both.

use std::collections::{ BTreeSet , HashMap };

use crate::docs::paths::Path;
use crate::json::{ Json , Object , add , is_held , negate };

/// A doc that has what both sides did.
#[ derive( Debug , PartialEq ) ]
pub( super ) struct Merged {
	pub data: Object ,
	/// The fields that both changed, and in which only one of the two values could stay.
	pub clashes: Vec<Path> ,
}

/// Puts together what two sides made of the same doc. `base` is the last state that both had. Where
/// only one value can stay, it is that of `one` if `one_wins`.
pub( super ) fn merge( base: &Object , one: &Object , other: &Object , one_wins: bool ) -> Merged {
	let ( winner , loser ) = if one_wins { ( one , other ) } else { ( other , one ) };
	let mut clashes = Vec::new();
	let data = objects( base , winner , loser , None , &mut clashes );
	Merged { data , clashes }
}

fn is_same( one: Option<&Json> , other: Option<&Json> ) -> bool {
	one == other || one.map( Json::plain ) == other.map( Json::plain )
}

fn objects(
	base: &Object ,
	winner: &Object ,
	loser: &Object ,
	at: Option<&Path> ,
	clashes: &mut Vec<Path> ,
) -> Object {
	let names: BTreeSet<_> = base.keys().chain( winner.keys() ).chain( loser.keys() ).collect();
	let mut merged = Object::new();
	for name in names {
		let path = at.map_or_else( || Path::at_top( name ) , |at| at.inside( name ) );
		let value = values( base.get( name ) , winner.get( name ) , loser.get( name ) , path , clashes );
		merged.extend( value.map( |value| ( name.clone() , value ) ) );
	}
	merged
}

fn values(
	base: Option<&Json> ,
	winner: Option<&Json> ,
	loser: Option<&Json> ,
	path: Path ,
	clashes: &mut Vec<Path> ,
) -> Option<Json> {
	if is_same( base , loser ) {
		return winner.cloned();
	}
	if is_same( base , winner ) {
		return loser.cloned();
	}
	let nothing = Object::new();
	match ( base , winner , loser ) {
		( Some( Json::Number( base ) ) , Some( Json::Number( one ) ) , Some( Json::Number( other ) ) )
			if [ base , one , other ].iter().all( |number| is_held( number ) ) =>
		{
			// What each of them added counts.
			let sum = add( other , &negate( base ) ).and_then( |by| add( one , &by ) );
			if let Some( sum ) = sum {
				return Some( Json::Number( sum ) );
			}
		}
		( Some( Json::List( base ) ) , Some( Json::List( one ) ) , Some( Json::List( other ) ) ) => {
			return Some( Json::List( lists( base , one , other ) ) );
		}
		( None , Some( Json::List( one ) ) , Some( Json::List( other ) ) ) if !is_same( winner , loser ) => {
			return Some( Json::List( lists( &[] , one , other ) ) );
		}
		( Some( Json::Object( base ) ) , Some( Json::Object( one ) ) , Some( Json::Object( other ) ) ) => {
			return Some( Json::Object( objects( base , one , other , Some( &path ) , clashes ) ) );
		}
		( None , Some( Json::Object( one ) ) , Some( Json::Object( other ) ) ) => {
			return Some( Json::Object( objects( &nothing , one , other , Some( &path ) , clashes ) ) );
		}
		_ => {}
	}
	if !is_same( winner , loser ) {
		clashes.push( path );
	}
	winner.cloned()
}

/// How often each item is there.
fn count( items: &[ String ] ) -> HashMap<&str , usize> {
	let mut counts = HashMap::new();
	for item in items {
		*counts.entry( item.as_str() ).or_default() += 1;
	}
	counts
}

/// The list of the winner, without what the other one took out, and with what they put in. That comes
/// after the item that it came after there, or at the end if that one is gone.
fn lists( base: &[ Json ] , winner: &[ Json ] , loser: &[ Json ] ) -> Vec<Json> {
	let plain = |list: &[ Json ]| list.iter().map( Json::plain ).collect::<Vec<_>>();
	let ( was , theirs ) = ( plain( base ) , plain( loser ) );
	let ( had , has ) = ( count( &was ) , count( &theirs ) );
	let mut gone: HashMap<&str , usize> = had
		.iter()
		.map( |( item , times )| ( *item , times.saturating_sub( has.get( item ).copied().unwrap_or( 0 ) ) ) )
		.collect();
	// Of equal items the last ones go, and the last ones are new.
	let mut merged: Vec<( String , Json )> = Vec::new();
	for ( item , value ) in plain( winner ).into_iter().zip( winner ).rev() {
		match gone.get_mut( item.as_str() ) {
			Some( left ) if *left > 0 => *left -= 1 ,
			_ => merged.push( ( item , value.clone() ) ) ,
		}
	}
	merged.reverse();
	let mut seen: HashMap<&str , usize> = HashMap::new();
	for ( at , ( item , value ) ) in theirs.iter().zip( loser ).enumerate() {
		let times = seen.entry( item ).or_default();
		*times += 1;
		if *times <= had.get( item.as_str() ).copied().unwrap_or( 0 ) {
			continue;
		}
		let place = match at.checked_sub( 1 ).map( |before| &theirs[ before ] ) {
			None => 0 ,
			Some( before ) => merged
				.iter()
				.rposition( |( one , _ )| one == before )
				.map_or( merged.len() , |found| found + 1 ) ,
		};
		merged.insert( place , ( item.clone() , value.clone() ) );
	}
	merged.into_iter().map( |( _ , value )| value ).collect()
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	fn object( json: Option<Json> ) -> Object {
		match json {
			Some( Json::Object( object ) ) => object ,
			other => panic!( "{other:?} is not an object" ) ,
		}
	}

	/// The shell runs the same cases, in `tests/browser/merging.spec.js`.
	#[ test ]
	fn both_sides_as_the_shell_puts_them_together() {
		let text = include_bytes!( "../../tests/alike/merging.json" );
		let Some( Json::List( cases ) ) = object( Json::parse( text ).ok() ).remove( "cases" ) else {
			panic!( "no cases" )
		};
		assert!( cases.len() >= 20 );
		for case in cases {
			let mut case = object( Some( case ) );
			let about = case.remove( "about" );
			let [ base , one , other , want ] =
				[ "base" , "one" , "other" , "want" ].map( |name| object( case.remove( name ) ) );
			let clashes = case.remove( "clashes" ).unwrap_or( Json::List( Vec::new() ) );
			let show = |merged: Merged| {
				let paths = merged.clashes.iter().map( |path| path.to_string().into() ).collect();
				( Json::Object( merged.data ).plain() , Json::List( paths ) )
			};
			let wanted = ( Json::Object( want ).plain() , clashes );
			assert_eq!( show( merge( &base , &one , &other , true ) ) , wanted , "{about:?}" );
			// Both sides come to the same, whichever does it.
			assert_eq!( show( merge( &base , &other , &one , false ) ) , wanted , "{about:?}" );
		}
	}
}
