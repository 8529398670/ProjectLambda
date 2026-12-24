use crate::actions::{ Change , Clash , How , Note , Outcome , name_of , take_back };
use crate::docs::paths::Path;
use crate::docs::try_change;
use crate::json::{ Json , Object };

/// The doc, and whether it is there. One that is deleted has what would come back.
#[ derive( Clone , Debug , PartialEq ) ]
struct Doc {
	is_there: bool ,
	data: Object ,
}

impl Doc {
	/// Makes one change, and gives what its note has, written and read again.
	fn step( &mut self , verb: &str , input: &Object ) -> Vec<Change> {
		let ( before , how ) = (
			self.data.clone() ,
			match verb {
				"docs.delete" => {
					self.is_there = false;
					How::Deleted
				}
				"docs.restore" => {
					self.is_there = true;
					How::Restored
				}
				_ => {
					let how;
					( self.data , how ) = try_change( verb , input , before_of( self ) );
					self.is_there = true;
					how
				}
			} ,
		);
		written( how.changes( &before , &self.data ) )
	}

	fn back( &mut self , notes: &[ Vec<Change> ] ) -> ( Vec<Change> , Vec<Clash> ) {
		let changes = notes.iter().rev().flat_map( |changes| changes.iter().rev() );
		let Outcome { is_there , data , changes , clashes } =
			take_back( changes , self.is_there , &self.data );
		if is_there {
			self.data = data;
		}
		self.is_there = is_there;
		( written( changes ) , clashes )
	}

	fn shown( &self ) -> String {
		if self.is_there { Json::Object( self.data.clone() ).plain() } else { "null".to_owned() }
	}
}

fn before_of( doc: &Doc ) -> Object {
	if doc.is_there { doc.data.clone() } else { Object::new() }
}

/// What is left of a note once it was saved.
fn written( changes: Vec<Change> ) -> Vec<Change> {
	let note = Note { label: Some( "a".to_owned() ) , name: "b".to_owned() , changes };
	let read = Note::read( note.write().as_bytes() ).unwrap();
	assert_eq!( read , note );
	read.changes
}

fn object( value: Option<Json> ) -> Object {
	match value {
		Some( Json::Object( object ) ) => object ,
		other => panic!( "{other:?}" ) ,
	}
}

fn list( value: Option<Json> ) -> Vec<Json> {
	match value {
		None => Vec::new() ,
		Some( Json::List( list ) ) => list ,
		other => panic!( "{other:?}" ) ,
	}
}

fn text( value: Option<Json> ) -> String {
	match value {
		Some( Json::Text( text ) ) => text ,
		other => panic!( "{other:?}" ) ,
	}
}

fn cases() -> Object {
	object( Json::parse( include_bytes!( "../../tests/alike/undo.json" ) ).ok() )
}

fn show( clash: Clash ) -> Json {
	let path = clash.path.map( |path| ( "path" , path.to_string().into() ) );
	Json::object( path.into_iter().chain( clash.value.map( |value| ( "value" , value ) ) ) )
}

fn show_changes( changes: Vec<Change> ) -> String {
	let note = Note { label: None , name: String::new() , changes }.write();
	object( Json::parse( note.as_bytes() ).ok() )[ "changes" ].plain()
}

#[ test ]
fn changes_go_back_and_again() {
	for case in list( cases().remove( "cases" ) ) {
		let mut case = object( Some( case ) );
		let about = text( case.remove( "about" ) );
		let data = case.remove( "data" );
		let is_there = data.is_some();
		let mut doc =
			Doc { is_there , data: data.map( |data| object( Some( data ) ) ).unwrap_or_default() };
		let steps = list( case.remove( "steps" ) );
		let own = match case.remove( "own" ) {
			Some( Json::Number( own ) ) => own.parse().unwrap() ,
			_ => steps.len() ,
		};
		let mut notes = Vec::new();
		for step in steps {
			let mut step = list( Some( step ) );
			let ( input , verb ) = ( object( step.pop() ) , text( step.pop() ) );
			notes.push( doc.step( &verb , &input ) );
		}
		if case.contains_key( "notes" ) {
			let wanted: Vec<_> = list( case.remove( "notes" ) ).iter().map( Json::plain ).collect();
			let got: Vec<_> = notes.iter().cloned().map( show_changes ).collect();
			assert_eq!( got , wanted , "{about}" );
		}
		let before = doc.shown();
		let ( again , clashes ) = doc.back( &notes[ ..own ] );
		assert_eq!( doc.shown() , case.remove( "want" ).unwrap().plain() , "{about}" );
		let clashes = Json::List( clashes.into_iter().map( show ).collect() ).plain();
		let wanted = Json::List( list( case.remove( "clashes" ) ) ).plain();
		assert_eq!( clashes , wanted , "{about}" );
		doc.back( &[ again ] );
		let wanted = case.remove( "again" ).map_or( before , |again| again.plain() );
		assert_eq!( doc.shown() , wanted , "{about}, again" );
		assert!( case.is_empty() , "{about}: {case:?}" );
	}
}

#[ test ]
fn what_a_doc_is_called() {
	for case in list( cases().remove( "names" ) ) {
		let mut case = object( Some( case ) );
		let field = case.remove( "field" ).map( |field| Path::parse( &text( Some( field ) ) ).unwrap() );
		let data = object( case.remove( "data" ) );
		assert_eq!( name_of( &data , field.as_ref() ) , text( case.remove( "want" ) ) );
	}
}

/// The generator of the made-up rows. The one in `tests/browser/undo_rules.spec.js` gives the same.
struct Rows( u64 );

impl Rows {
	fn next( &mut self , most: u64 ) -> u64 {
		self.0 = self.0 * 48271 % 2_147_483_647;
		self.0 % most
	}

	fn row( &mut self , is_there: bool ) -> ( &'static str , String ) {
		if !is_there {
			return ( "docs.restore" , "{}".to_owned() );
		}
		let place = [ "a" , "/b/c" , "/b/d/e" , "/x/y/z" ][ self.next( 4 ) as usize ];
		let value = [ "1" , "\"text\"" , "null" , "{\"k\":[1,2]}" , "2.50" ][ self.next( 5 ) as usize ];
		let number = self.next( 1000 );
		let counter = [ "n" , "/m/n" ][ self.next( 2 ) as usize ];
		let kind = self.next( 20 );
		match kind {
			0..=5 => ( "docs.set" , format!( r#"{{"fields":{{"{place}":{value}}}}}"# ) ) ,
			6 | 7 => ( "docs.remove" , format!( r#"{{"fields":["{place}"]}}"# ) ) ,
			8..=10 => (
				"docs.add_to_number" ,
				format!( r#"{{"field":"{counter}","by":{}.{}}}"# , number / 10 , number % 10 ) ,
			) ,
			11..=14 => (
				"docs.add_to_list" ,
				format!( r#"{{"field":"l","items":[{},{value}]}}"# , number % 5 ) ,
			) ,
			15 | 16 => (
				"docs.remove_from_list" ,
				format!( r#"{{"field":"l","items":[{}]}}"# , number % 5 ) ,
			) ,
			17 => ( "docs.replace" , format!( r#"{{"data":{{"a":{value},"l":[{number}]}}}}"# ) ) ,
			_ => ( "docs.delete" , "{}".to_owned() ) ,
		}
	}
}

#[ test ]
fn many_rows_go_back_and_again() {
	let mut wanted = object( cases().remove( "rows" ) );
	let ( mut rows , mut digest ) = ( Rows( 1 ) , 0_u64 );
	let mut add = |shown: &str| {
		for byte in shown.bytes() {
			digest = ( digest * 31 + u64::from( byte ) ) % 2_147_483_647;
		}
	};
	let mut doc = Doc { is_there: true , data: Object::new() };
	let ( mut states , mut notes ) = ( vec![ doc.shown() ] , Vec::new() );
	for _ in 0..2000 {
		let ( verb , input ) = rows.row( doc.is_there );
		notes.push( doc.step( verb , &object( Json::parse( input.as_bytes() ).ok() ) ) );
		add( &doc.shown() );
		states.push( doc.shown() );
	}
	let mut again = Vec::new();
	for ( at , note ) in notes.iter().enumerate().rev() {
		let ( changes , clashes ) = doc.back( std::slice::from_ref( note ) );
		assert!( clashes.is_empty() , "{at}: {clashes:?}" );
		assert_eq!( doc.shown() , states[ at ] , "back to {at}" );
		add( &doc.shown() );
		again.push( changes );
	}
	for ( at , note ) in again.iter().rev().enumerate() {
		assert!( doc.back( std::slice::from_ref( note ) ).1.is_empty() , "{at}" );
		assert_eq!( doc.shown() , states[ at + 1 ] , "again to {}" , at + 1 );
		add( &doc.shown() );
	}
	assert_eq!( wanted.remove( "digest" ) , Some( digest.into() ) );
}
