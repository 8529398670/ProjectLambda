"""Tests the lambda count-words, which is there in four languages."""

import unittest

from lambdas import call , doc

NAMES = [ "count-words" , "count-words-go" , "count-words-python" , "count-words-javascript" ]


class CountWords( unittest.TestCase ):
	def test_words_of_titles_and_texts( self ):
		notes = [ doc( "a" , { "title": "Oat milk" , "text": " two\nmore  words, here " } ) , doc( "b" , { "title": "" } ) ]
		for name in NAMES:
			with self.subTest( name ):
				answer , requests = call( name , {} , { "notes": notes } )
				self.assertEqual( answer , { "result": { "notes": 2 , "words": 6 } } )
				names = [ requests[ 0 ][ name ] for name in ( "key" , "request_id" , "action_id" ) ]
				self.assertEqual( names , [ "a-key" , "a-request" , "an-action" ] )

	def test_no_notes( self ):
		for name in NAMES:
			with self.subTest( name ):
				self.assertEqual( call( name , {} )[ 0 ] , { "result": { "notes": 0 , "words": 0 } } )

	def test_every_part_is_read( self ):
		notes = [ doc( f"n{number}" , { "title": "one two" } ) for number in range( 7 ) ]
		for name in NAMES:
			with self.subTest( name ):
				answer , requests = call( name , {} , { "notes": notes } , part=3 )
				self.assertEqual( answer , { "result": { "notes": 7 , "words": 14 } } )
				self.assertEqual( len( requests ) , 3 )

	def test_fields_of_another_type( self ):
		notes = [ doc( "a" , { "title": 3 , "text": None } ) , doc( "b" , { "title": [ "a" ] , "text": "one" } ) ]
		for name in NAMES:
			with self.subTest( name ):
				self.assertEqual( call( name , {} , { "notes": notes } )[ 0 ][ "result" ][ "words" ] , 1 )

	def test_an_error_of_the_host_is_passed_on( self ):
		error = { "code": "too_big" , "message": "Too much." , "details": { "limit": 5 } }
		for name in NAMES:
			with self.subTest( name ):
				answers = { "docs.list": lambda _: ( 413 , { "error": error } ) }
				answer , _ = call( name , {} , answers=answers )
				self.assertEqual( answer , { "error": error | { "status": 413 } } )


if __name__ == "__main__":
	unittest.main()
