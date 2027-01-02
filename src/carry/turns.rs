//! How the two sides of a mirror take turns with one doc. `shell/js/turns.js` has the same rules for
//! docs that the host cannot open, and `tests/alike/turns.json` checks both.
//!
//! The side that the doc is from says what both are to have, under the next number. The side with the
//! copy takes that, and says under the same number what it has then. Until the other one has followed,
//! a side can only say its last word anew. So whatever is between two words was done once.

use anyhow::{ Result , anyhow };
use jiff::Timestamp;

use super::merging::merge;
use crate::json::{ Json , Object };

/// A doc as both sides can write it: with the UUIDs of the side that it is from.
#[ derive( Clone , Debug , Default , PartialEq ) ]
pub( super ) struct Content {
	/// There is none if it is in the trash.
	pub data: Option<Object> ,
	/// What is known of its files, by their UUIDs.
	pub files: Object ,
	pub delete_at: Option<String> ,
}

/// What one side said last.
#[ derive( Clone , Debug ) ]
pub( super ) struct Word {
	pub content: Content ,
	/// What lost against it, for the history of the other side.
	pub lost: Option<Object> ,
	pub number: u64 ,
	/// When a person last changed it there.
	pub at: Timestamp ,
	/// Whether it is what the other side said before, and nothing was lost.
	pub is_same: bool ,
}

/// A doc as it is on a side now.
#[ derive( Clone , Debug ) ]
pub( super ) struct Now {
	pub content: Content ,
	pub at: Timestamp ,
	/// Whether the mirror has put it into the trash.
	pub is_gone: bool ,
}

/// What a side does next.
#[ derive( Clone , Debug ) ]
pub( super ) struct Turn {
	pub word: Word ,
	/// What goes into its history first, because the doc never was like that here.
	pub first: Option<Object> ,
	/// Whether the doc stays as it is, whatever the word says.
	pub stays: bool ,
}

impl Content {
	/// Reads what `write` gives.
	pub fn read( text: &str ) -> Result<( Self , Option<Object> )> {
		let Ok( Json::Object( mut all ) ) = Json::parse( text.as_bytes() ) else {
			return Err( anyhow!( "what a side of a mirror said cannot be read" ) );
		};
		let mut object = |name: &str| match all.remove( name ) {
			Some( Json::Object( found ) ) => Some( found ) ,
			_ => None ,
		};
		let ( data , files , lost ) = ( object( "data" ) , object( "files" ) , object( "lost" ) );
		let delete_at = match all.remove( "delete_at" ) {
			Some( Json::Text( at ) ) => Some( at ) ,
			_ => None ,
		};
		Ok( ( Self { data , files: files.unwrap_or_default() , delete_at } , lost ) )
	}

	pub fn write( &self , lost: Option<&Object> ) -> String {
		let object =
			|one: Option<&Object>| one.map_or( Json::Null , |one| Json::Object( one.clone() ) );
		let parts = [
			( "data" , object( self.data.as_ref() ) ) ,
			( "files" , Json::Object( self.files.clone() ) ) ,
			( "delete_at" , self.delete_at.clone().into() ) ,
			( "lost" , object( lost ) ) ,
		];
		Json::object( parts ).to_string()
	}

	pub fn is_same( &self , other: &Self ) -> bool {
		let plain =
			|one: &Option<Object>| one.as_ref().map( |one| Json::Object( one.clone() ).plain() );
		// In the trash nothing else counts.
		plain( &self.data ) == plain( &other.data )
			&& ( self.data.is_none()
				|| self.delete_at == other.delete_at
					&& Json::Object( self.files.clone() ).plain()
						== Json::Object( other.files.clone() ).plain() )
	}
}

/// Puts together what two sides made of `base`, and says what lost if something did.
fn combine( base: &Content , one: &Content , other: &Content , one_wins: bool ) -> ( Content , bool ) {
	let pick = |one_wins: bool| if one_wins { one.clone() } else { other.clone() };
	let ( data_one , data_other ) = match ( &one.data , &other.data ) {
		( Some( data_one ) , Some( data_other ) ) => ( data_one , data_other ) ,
		( None , None ) => return ( one.clone() , false ) ,
		// One side has it in the trash and the other one does not. What is as it was does not count.
		_ if one.is_same( base ) => return ( pick( false ) , false ) ,
		_ if other.is_same( base ) => return ( pick( true ) , false ) ,
		_ => return ( pick( one_wins ) , true ) ,
	};
	let nothing = Object::new();
	let merged = merge( base.data.as_ref().unwrap_or( &nothing ) , data_one , data_other , one_wins );
	let files = merge( &base.files , &one.files , &other.files , one_wins ).data;
	let delete_at =
		if one.delete_at == base.delete_at || !one_wins && other.delete_at != base.delete_at {
			&other.delete_at
		} else {
			&one.delete_at
		};
	let content = Content { data: Some( merged.data ) , files , delete_at: delete_at.clone() };
	( content , !merged.clashes.is_empty() )
}

/// What the side does next that the doc is from.
pub( super ) fn of_original(
	now: &Now ,
	own: Option<&Word> ,
	theirs: Option<&Word> ,
	is_one_way: bool ,
) -> Option<Turn> {
	let Some( own ) = own else {
		// One that was in the trash before anybody saw it goes nowhere.
		now.content.data.as_ref()?;
		let word = Word {
			content: now.content.clone() ,
			lost: None ,
			number: 1 ,
			at: now.at ,
			is_same: false ,
		};
		return Some( Turn { word , first: None , stays: true } );
	};
	let is_changed = !now.content.is_same( &own.content );
	let Some( theirs ) = theirs.filter( |theirs| theirs.number == own.number ) else {
		// The other side has not followed yet, so it only ever sees this.
		return is_changed.then( || Turn {
			word: Word {
				content: now.content.clone() ,
				lost: own.lost.clone() ,
				number: own.number ,
				at: now.at ,
				is_same: false ,
			} ,
			first: None ,
			stays: true ,
		});
	};
	if is_one_way || theirs.is_same {
		return is_changed.then( || Turn {
			word: Word {
				content: now.content.clone() ,
				lost: None ,
				number: own.number + 1 ,
				at: now.at ,
				is_same: false ,
			} ,
			first: None ,
			stays: true ,
		});
	}
	let wins = is_changed && now.at >= theirs.at;
	let ( content , is_clash ) = combine( &own.content , &now.content , &theirs.content , wins );
	Some( settled( now , theirs , content , is_clash , wins , own.number + 1 ) )
}

/// What the side does next that has the copy. There is no `now` if it has none yet.
pub( super ) fn of_copy(
	now: Option<&Now> ,
	own: Option<&Word> ,
	theirs: &Word ,
	is_one_way: bool ,
) -> Option<Turn> {
	let taken = |first: Option<Object> , stays: bool| Turn {
		word: Word { lost: None , is_same: true , ..theirs.clone() } ,
		first ,
		stays ,
	};
	let Some( now ) = now else { return own.is_none().then( || taken( None , false ) ) };
	let is_behind = own.is_none_or( |own| own.number < theirs.number );
	if is_one_way {
		// Whoever has the copy can delete it, and then it stays away until they want it back.
		let is_away = now.content.data.is_none() && !now.is_gone;
		if is_away {
			return is_behind.then( || taken( None , true ) );
		}
		return ( is_behind || !now.content.is_same( &theirs.content ) ).then( || taken( None , false ) );
	}
	let empty = Content::default();
	let base = own.map_or( &empty , |own| &own.content );
	let is_changed = !now.content.is_same( base );
	if !is_behind {
		return is_changed.then( || Turn {
			word: Word {
				content: now.content.clone() ,
				lost: None ,
				number: theirs.number ,
				at: now.at ,
				is_same: now.content.is_same( &theirs.content ) ,
			} ,
			first: None ,
			stays: true ,
		});
	}
	if !is_changed {
		return Some( taken( theirs.lost.clone() , false ) );
	}
	// At the same moment it is the original that counts.
	let wins = now.at > theirs.at;
	let ( content , is_clash ) = combine( base , &now.content , &theirs.content , wins );
	Some( settled( now , theirs , content , is_clash , wins , theirs.number ) )
}

/// After both sides changed something.
fn settled(
	now: &Now ,
	theirs: &Word ,
	content: Content ,
	is_clash: bool ,
	wins: bool ,
	number: u64 ,
) -> Turn {
	let lost = |loses: bool , one: &Content| one.data.clone().filter( |_| is_clash && loses );
	// What lost is in the history of its own side anyway.
	let first = lost( wins , &theirs.content ).or_else( || theirs.lost.clone() );
	let tells = lost( !wins , &now.content );
	Turn {
		stays: content.is_same( &now.content ) && first.is_none() ,
		first ,
		word: Word {
			is_same: content.is_same( &theirs.content ) && tells.is_none() ,
			lost: tells ,
			at: now.at.max( theirs.at ) ,
			content ,
			number ,
		} ,
	}
}

#[ cfg( test ) ]
mod tests {
	use serde_json::Value;

	use super::*;

	/// One side as the test plays it.
	struct Played {
		now: Option<Now> ,
		word: Option<Word> ,
		old: Vec<Object> ,
	}

	fn object( value: &Value ) -> Option<Object> {
		match Json::parse( value.to_string().as_bytes() ).unwrap() {
			Json::Object( object ) => Some( object ) ,
			_ => None ,
		}
	}

	fn time( second: usize ) -> Timestamp {
		Timestamp::from_second( i64::try_from( second ).unwrap() ).unwrap()
	}

	impl Played {
		fn change( &mut self , data: &Value , at: usize ) {
			let content = Content { data: object( data ) , ..Content::default() };
			self.now = Some( Now { content , at: time( at ) , is_gone: false } );
		}

		fn follow( &mut self , turn: Turn ) {
			self.old.extend( turn.first );
			if !turn.stays {
				let is_gone = turn.word.content.data.is_none();
				let now = Now { content: turn.word.content.clone() , at: turn.word.at , is_gone };
				if let Some( before ) = self.now.replace( now ).and_then( |one| one.content.data ) {
					self.old.push( before );
				}
			}
			self.word = Some( turn.word );
		}
	}

	#[ test ]
	fn both_sides_take_turns_as_in_the_shell() {
		let all: Value =
			serde_json::from_str( include_str!( "../../tests/alike/turns.json" ) ).unwrap();
		for case in all.as_array().unwrap() {
			let name = case[ "name" ].as_str().unwrap();
			let is_one_way = case[ "one_way" ] == true;
			let side = || Played { now: None , word: None , old: Vec::new() };
			let mut sides = [ side() , side() ];
			for ( at , step ) in case[ "steps" ].as_array().unwrap().iter().enumerate() {
				let step = step.as_array().unwrap();
				match step[ 0 ].as_str().unwrap() {
					"original" => sides[ 0 ].change( &step[ 1 ] , at ) ,
					"copy" => sides[ 1 ].change( &step[ 1 ] , at ) ,
					"original turn" => {
						let [ own , other ] = &mut sides;
						let now = own.now.as_ref().unwrap();
						let turn = of_original(
							now ,
							own.word.as_ref() ,
							other.word.as_ref() ,
							is_one_way ,
						);
						if let Some( turn ) = turn {
							own.follow( turn );
						}
					}
					"copy turn" => {
						let [ other , own ] = &mut sides;
						let theirs = other.word.as_ref().unwrap();
						let turn =
							of_copy( own.now.as_ref() , own.word.as_ref() , theirs , is_one_way );
						if let Some( turn ) = turn {
							own.follow( turn );
						}
					}
					other => panic!( "{other}" ) ,
				}
			}
			let want = [ "original" , "copy" ];
			for ( side , who ) in sides.iter().zip( want ) {
				let now = side.now.as_ref().and_then( |now| now.content.data.clone() );
				assert_eq!( now , object( &case[ who ] ) , "{name}: the {who}" );
				if let Some( old ) = case.get( format!( "{who}_had" ) ) {
					let old = object( old ).unwrap();
					assert!( side.old.contains( &old ) , "{name}: what the {who} had" );
				}
			}
		}
	}
}
