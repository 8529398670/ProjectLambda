//! What an address of an app means.

use std::collections::BTreeMap;

/// The parts of an address such as `/todo/~family/reports/k7`.
#[ derive( Debug , PartialEq , Eq ) ]
pub( super ) struct Address<'a> {
     pub slug: &'a str ,
     /// The short name of an instance. A plain address has none.
     pub instance: Option<&'a str> ,
     /// The page's path and the view, either empty or starting with a /.
     pub rest: &'a str ,
}

/// Reads a path exactly as it was sent, except that one / at the end is dropped.
/// There is none for a path that leads nowhere, whatever apps there are.
pub( super ) fn read( path: &str ) -> Option<Address<'_>> {
     if !is_clean( path ) {
          return None;
     }
     let path = path.strip_suffix( '/' ).unwrap_or( path );
     let ( slug , rest ) = split( path )?;
     match split( rest ) {
          Some( ( part , rest ) ) if part.starts_with( '~' ) => {
               Some( Address { slug , instance: Some( &part[ 1.. ] ) , rest } )
          }
          _ => Some( Address { slug , instance: None , rest } ) ,
     }
}

/// Takes the first part off a path. What is left is empty or starts with a /.
fn split( path: &str ) -> Option<( &str , &str )> {
     let path = path.strip_prefix( '/' )?;
     Some( path.split_at( path.find( '/' ).unwrap_or( path.len() ) ) )
}

fn is_clean( path: &str ) -> bool {
     path.starts_with( '/' )
          && !path.contains( [ '?' , '#' , '%' ] )
          && !path.contains( "//" )
          && !path.split( '/' ).any( |part| part == "." || part == ".." )
}

/// Says what is wrong with the path that a page is given in an app's file.
pub( super ) fn check( path: &str ) -> Result<() , &'static str> {
     // What a browser would write in another way could never match.
     let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/-._~".contains( &byte );
     if !path.starts_with( '/' ) {
          Err( "must start with a /" )
     } else if path != "/" && path.ends_with( '/' ) {
          Err( "must not end with a /" )
     } else if path.starts_with( "/~" ) {
          Err( "must not start with /~, because an instance is named there" )
     } else if !is_clean( path ) || !path.bytes().all( plain ) {
          Err( "can have only letters, digits, -, ., _ and ~ between single /" )
     } else {
          Ok( () )
     }
}

/// Finds the page with the longest path that matches whole parts of `rest`, and the
/// view that is left.
pub( super ) fn find<'a , T>(
     pages: &'a BTreeMap<String , T> ,
     rest: &'a str ,
) -> Option<( &'a str , &'a T , &'a str )> {
     let mut path = rest;
     loop {
          let name = if path.is_empty() { "/" } else { path };
          if let Some( ( name , page ) ) = pages.get_key_value( name ) {
               let view = &rest[ path.len().. ];
               return Some( ( name , page , if view.is_empty() { "/" } else { view } ) );
          }
          path = &path[ ..path.rfind( '/' )? ];
     }
}

#[ cfg( test ) ]
mod tests {
     use super::*;

     /// Gives slug, instance, page and view with a space between.
     fn found( path: &str ) -> Option<String> {
          let pages = [ "/" , "/reports" , "/reports/old/all" , "/Cards" ];
          let pages = pages.map( |path| ( path.to_owned() , () ) ).into();
          let address = read( path )?;
          let ( page , () , view ) = find( &pages , address.rest )?;
          Some( format!( "{} {} {page} {view}" , address.slug , address.instance.unwrap_or( "-" ) ) )
     }

     #[ test ]
     fn what_an_address_means() {
          for ( path , want ) in [
               ( "/todo" , "todo - / /" ) ,
               ( "/todo/" , "todo - / /" ) ,
               ( "/todo/card/k7" , "todo - / /card/k7" ) ,
               ( "/todo/card/k7/" , "todo - / /card/k7" ) ,
               ( "/todo/reports" , "todo - /reports /" ) ,
               ( "/todo/reports/" , "todo - /reports /" ) ,
               ( "/todo/reports/k7" , "todo - /reports /k7" ) ,
               ( "/todo/reportsk7" , "todo - / /reportsk7" ) ,
               ( "/todo/reports/old" , "todo - /reports /old" ) ,
               ( "/todo/reports/old/all" , "todo - /reports/old/all /" ) ,
               ( "/todo/reports/old/all/a/b" , "todo - /reports/old/all /a/b" ) ,
               ( "/todo/reports/old/allk" , "todo - /reports /old/allk" ) ,
               ( "/todo/cards" , "todo - / /cards" ) ,
               ( "/todo/Cards" , "todo - /Cards /" ) ,
               ( "/todo/~family" , "todo family / /" ) ,
               ( "/todo/~family/" , "todo family / /" ) ,
               ( "/todo/~family/reports/k7" , "todo family /reports /k7" ) ,
               ( "/todo/~" , "todo  / /" ) ,
               ( "/todo/a/~family" , "todo - / /a/~family" ) ,
               ( "/todo/~family/~lab" , "todo family / /~lab" ) ,
               ( "/Todo" , "Todo - / /" ) ,
               ( "/todo/..." , "todo - / /..." ) ,
               ( "/todo/.a" , "todo - / /.a" ) ,
               ( "/todo/é" , "todo - / /é" ) ,
          ] {
               assert_eq!( found( path ).as_deref() , Some( want ) , "{path}" );
          }
          for path in [
               "" ,
               "/" ,
               "//" ,
               "todo" ,
               "/todo//" ,
               "//todo" ,
               "/todo//a" ,
               "/todo?" ,
               "/todo?a=1" ,
               "/todo#" ,
               "/todo/a#b" ,
               "/todo/%61" ,
               "/todo/a%2Fb" ,
               "/todo/." ,
               "/todo/.." ,
               "/todo/../a" ,
               "/todo/./a" ,
               "/todo/a/.." ,
               "/./todo" ,
          ] {
               assert_eq!( found( path ) , None , "{path}" );
          }
     }

     #[ test ]
     fn an_app_without_a_first_page() {
          let pages = [ ( "/reports".to_owned() , 1 ) ].into();
          assert_eq!( find( &pages , "/reports/a" ) , Some( ( "/reports" , &1 , "/a" ) ) );
          assert_eq!( ( find( &pages , "" ) , find( &pages , "/a" ) ) , ( None , None ) );
     }

     #[ test ]
     fn paths_of_pages() {
          for good in [ "/" , "/reports" , "/reports/old" , "/a/~b" , "/A-b_c.d" ] {
               assert_eq!( check( good ) , Ok( () ) , "{good}" );
          }
          for bad in [
               "" , "a" , "/a/" , "//" , "/a//b" , "/~a" , "/~" , "/." , "/a/.." , "/a?b" , "/a#b" , "/a%20b" ,
               "/a b" , "/é" , "/a\n" ,
          ] {
               assert!( check( bad ).is_err() , "{bad}" );
          }
     }
}
