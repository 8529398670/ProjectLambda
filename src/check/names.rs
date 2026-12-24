//! What keeps someone with a screen reader, or with poor sight, from using a page, as far as it
//! can be seen in its HTML.

use super::html::Tag;

/// Fields that say by themselves what they are, or that nobody sees.
const NAMED: [ &str; 4 ] = [ "hidden" , "submit" , "reset" , "image" ];

/// The least that a page has to let someone zoom in.
const ZOOM: f64 = 2.0;

/// Gives where each thing is that has to change, and what to do. `scripts` are those of the page,
/// which can give a name later.
pub fn look( text: &str , tags: &[ Tag ] , scripts: &[ &str ] ) -> Vec<( usize , &'static str )> {
	let mut found = Vec::new();
	let lower = text.to_ascii_lowercase();
	let end_of = |tag: &Tag| {
		let end = format!( "</{}" , tag.name );
		lower[ tag.end.. ].find( &end ).map_or( text.len() , |at| tag.end + at )
	};
	let inside = |tag: &Tag| {
		let ( start , end ) = ( tag.end , end_of( tag ) );
		tags.iter().filter( move |one| one.at >= start && one.at < end )
	};
	// What is in a template is filled by a script.
	let templates: Vec<_> =
		tags.iter().filter( |tag| tag.name == "template" ).map( |tag| tag.at..end_of( tag ) ).collect();
	let is_later = |tag: &Tag| {
		templates.iter().any( |one| one.contains( &tag.at ) )
			|| tag.get( "id" ).is_some_and( |id| {
				!id.value.is_empty()
					&& scripts.iter().any( |script| names_later( script , &id.value ) )
			} )
	};
	for tag in tags {
		let has = |name: &str| tag.get( name ).is_some_and( |one| !one.value.trim().is_empty() );
		let is_named = has( "aria-label" ) || has( "aria-labelledby" ) || has( "title" );
		let kind = tag.get( "type" ).map( |one| one.value.to_ascii_lowercase() ).unwrap_or_default();
		match &*tag.name {
			"html" if !has( "lang" ) => {
				found.push( (
					tag.at ,
					"the page does not say its language. Write <html lang=\"en\">" ,
				) );
			}
			"meta" if is_zoom_blocked( tag ) => {
				found.push( (
					tag.at ,
					"this keeps people from zooming in. Leave out user-scalable and maximum-scale" ,
				) );
			}
			"img" if tag.get( "alt" ).is_none()
				&& !is_named && !is_hidden( tag )
				&& !is_later( tag ) =>
			{
				found.push( (
					tag.at ,
					"this picture has no name for a screen reader. Add alt, which is empty if the \
					 picture says nothing" ,
				) );
			}
			"button" if !is_named && !has( "data-i18n" ) && !is_later( tag ) => {
				let has_name = shows_text( &text[ tag.end..end_of( tag ) ] )
					|| inside( tag ).any( |one| {
						[ "data-i18n" , "aria-label" , "alt" ].iter().any( |name| {
							one.get( name ).is_some_and( |one| !one.value.trim().is_empty() )
						} )
					} );
				if !has_name {
					found.push( (
						tag.at ,
						"this button has no name for a screen reader. Give it a text, data-i18n, or an \
						 aria-label in the script" ,
					) );
				}
			}
			"input" | "select" | "textarea"
				if !is_named
					&& !has( "placeholder" )
					&& !NAMED.contains( &&*kind )
					&& !( kind == "button" && has( "value" ) )
					&& !is_later( tag ) =>
			{
				let id = tag.get( "id" ).map( |one| &*one.value );
				let is_labelled = tags.iter().any( |one| match &*one.name {
					"label" => {
						( id.is_some() && one.get( "for" ).map( |one| &*one.value ) == id )
							|| ( one.end <= tag.at && tag.at < end_of( one ) )
					}
					"host-field" => {
						one.end <= tag.at
							&& tag.at < end_of( one ) && inside( one ).any( |one| one.name == "label" )
					}
					_ => false ,
				} );
				if !is_labelled {
					found.push( (
						tag.at ,
						"this field has no name for a screen reader. Put a <label> and the field in a \
						 <host-field>" ,
					) );
				}
			}
			_ => {}
		}
	}
	found
}

fn is_hidden( tag: &Tag ) -> bool {
	tag.get( "aria-hidden" ).is_some_and( |one| one.value == "true" )
		|| tag.get( "role" ).is_some_and( |one| [ "none" , "presentation" ].contains( &&*one.value ) )
}

/// Whether a script knows the element and gives names or texts. It can be for another one, but a
/// warning that is wrong is worse than one that is missing.
fn names_later( script: &str , id: &str ) -> bool {
	script.contains( id )
		&& [ "aria-label" , "ariaLabel" , "textContent" , "innerText" , "i18n" , "alt" , "append" ]
			.iter()
			.any( |word| script.contains( word ) )
}

/// Whether there is something to read between the tags.
fn shows_text( inside: &str ) -> bool {
	let mut is_tag = false;
	inside.chars().any( |sign| {
		match sign {
			'<' => is_tag = true ,
			'>' => is_tag = false ,
			_ => return !is_tag && !sign.is_whitespace() ,
		}
		false
	} )
}

fn is_zoom_blocked( tag: &Tag ) -> bool {
	let is_viewport =
		tag.get( "name" ).is_some_and( |one| one.value.eq_ignore_ascii_case( "viewport" ) );
	let Some( content ) = tag.get( "content" ).filter( |_| is_viewport ) else { return false };
	content.value.to_ascii_lowercase().split( [ ',' , ';' ] ).any( |part| {
		let Some( ( name , value ) ) = part.split_once( '=' ) else { return false };
		match ( name.trim() , value.trim() ) {
			( "user-scalable" , value ) => value == "no" || value == "0" ,
			( "maximum-scale" , value ) => value.parse().is_ok_and( |most: f64| most < ZOOM ) ,
			_ => false ,
		}
	} )
}
