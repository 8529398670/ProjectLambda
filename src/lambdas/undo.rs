//! What a lambda did where the host cannot take it back, such as sending a mail. The lambda says
//! so with `run.outside`, and can name another one in its settings that takes it back.

use std::sync::Arc;
use std::sync::atomic::{ AtomicBool , Ordering };

use anyhow::Result;
use jiff::Timestamp;

use super::{ Asked , Lambdas };
use crate::actions::{ About , Direction , Kept , LambdaCall , Origin , Part , Recorder };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::log;
use crate::wire::{ Call , Failure , Input , Reach };

/// How much of an input and of a result is kept for the lambda that takes a call back, in bytes.
const MOST_KEPT: usize = 64_000;

/// Whether a running lambda did something that an undo of docs does not reach.
#[ derive( Clone , Debug , Default ) ]
pub struct Outside( Arc<Marks> );

#[ derive( Debug , Default ) ]
struct Marks {
	/// It said so itself.
	outside: AtomicBool ,
	/// It changed docs that only lambdas write.
	written: AtomicBool ,
}

impl Outside {
	/// Says that something was done that the host cannot take back.
	pub( crate ) fn mark( &self ) {
		self.0.outside.store( true , Ordering::Relaxed );
	}

	/// Says that docs were changed that only lambdas write.
	pub( crate ) fn mark_written( &self ) {
		self.0.written.store( true , Ordering::Relaxed );
	}
}

/// It says nothing about what a call reaches.
impl PartialEq for Outside {
	fn eq( &self , _: &Self ) -> bool {
		true
	}
}

impl Eq for Outside {}

/// What takes back calls, or does them again.
pub trait TakeBack: Send + Sync {
	/// Runs the lambda for that. Its own changes are a part of `about`.
	///
	/// # Errors
	///
	/// If there is none, or it fails.
	fn take_back( &self , call: &Call , about: About , action: Uuid , done: &LambdaCall ) -> Result<()>;
}

impl TakeBack for Lambdas {
	fn take_back( &self , call: &Call , about: About , action: Uuid , done: &LambdaCall ) -> Result<()> {
		let ( _ , direction ) = about.undoes.ok_or_else( Failure::cannot_undo )?;
		let found = self.find_live( &done.undo ).map_err( |_| Failure::cannot_undo() )?;
		let read = |text: &str| Json::parse( text.as_bytes() ).unwrap_or( Json::Null );
		let input = Json::object( [
			( "action" , action.into() ) ,
			( "direction" , if direction == Direction::Undo { "undo" } else { "redo" }.into() ) ,
			( "input" , read( &done.input ) ) ,
			( "result" , read( &done.result ) ) ,
		]);
		let input = Input::from( Object::from( [ ( "input".to_owned() , input ) ] ) );
		self.call_as( call , &input , &found , about ).map( drop )
	}
}

impl Lambdas {
	/// Notes that the call did something outside. A lambda uses this right before it does.
	pub( super ) fn outside( &self , call: &Call ) -> Result<Json> {
		let reach = call.reach()?;
		let run = reach.run.as_ref().ok_or_else( Failure::key_expired )?;
		let nothing = Json::Object( Object::new() );
		// The one that takes something back is not taken back itself. A check does nothing real.
		if run.about.undoes.is_some() || reach.trial.is_some() {
			return Ok( nothing );
		}
		let has_undo =
			self.apps.pieces().by_id( reach.piece ).is_some_and( |piece| piece.undo.is_some() );
		if has_undo && !reach.is_keyed {
			run.outside.mark();
		} else {
			self.mark_outside( call , reach )?;
		}
		Ok( nothing )
	}

	/// Marks the action as one that cannot be taken back.
	fn mark_outside( &self , call: &Call , reach: &Reach ) -> Result<()> {
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		instance.database.update( |tx| {
			let mut recorder = Recorder::new( Origin::of( call , reach ) , Timestamp::now() );
			recorder.mark_outside( tx )?;
			recorder.finish( tx )
		})
	}

	/// Whether the lambda that takes calls back can change everything that the one of this call can
	/// have changed where only lambdas write.
	fn writes_the_same( &self , asked: &Asked<'_> , undo: &str ) -> bool {
		let Ok( undo ) = self.find_live( undo ) else { return false };
		let all = asked.instance.collections.all();
		all.iter()
			.filter( |one| one.is_writer( asked.lambda.id ) )
			.all( |one| one.is_writer( undo.lambda.id ) )
	}

	/// Keeps what the lambda needs that takes a call back, if the call did something outside.
	pub( super ) fn keep_for_undo( &self , asked: &Asked<'_> , result: Option<&Json> ) {
		// Nobody can undo what came through a link.
		let marks = &asked.outside.0;
		let is_written = marks.written.load( Ordering::Relaxed );
		if !( marks.outside.load( Ordering::Relaxed ) || is_written ) || asked.reach.visit.is_some() {
			return;
		}
		let undo =
			asked.lambda.undo.clone().filter( |undo| {
				!is_written || !asked.is_keyed && self.writes_the_same( asked , undo )
			});
		if undo.is_none() && !is_written {
			return;
		}
		let nothing = Json::Object( Object::new() );
		let input = asked.input.value( "input" ).unwrap_or( &nothing ).to_string();
		let result = result.unwrap_or( &Json::Null ).to_string();
		let fits = input.len() <= MOST_KEPT && result.len() <= MOST_KEPT;
		let now = Timestamp::now();
		// It is a part of the same action as the docs that the lambda saved.
		let origin = Origin {
			group: asked.about.part_of.unwrap_or( asked.action_id ) ,
			about: asked.about.clone() ,
			..Origin::of( asked.call , asked.reach )
		};
		let kept = asked.instance.database.update( |tx| {
			let mut recorder = Recorder::new( origin , now );
			if let Some( undo ) = undo.filter( |_| fits ) {
				let part = Part::of_call( Uuid::random() , asked.action_id , now );
				let done = LambdaCall { undo , input , result , share: None };
				recorder.add( tx , part , &Kept::Call( done ) )?;
			} else {
				recorder.mark_outside( tx )?;
			}
			recorder.finish( tx )
		});
		if let Err( error ) = kept {
			log!( "[error] {} what takes it back is not kept: {error:#}" , asked.request_id );
		}
	}
}
