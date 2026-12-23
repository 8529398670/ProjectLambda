"""Runs the lambda sort-list against a pretend host."""

import json
import subprocess
import unittest
from http.server import BaseHTTPRequestHandler , HTTPServer
from pathlib import Path
from threading import Thread

MAIN = Path( __file__ ).resolve().parent.parent / "test-apps/lambdas/sort-list/main"


def card( name , title , order , done=False , wanted="todo" ):
     data = { "title": title , "list": wanted , "order": order , "done": done }
     return { "id": name , "revision": 7 , "data": data }


class PretendHost( HTTPServer ):
     """Has cards, takes batches, and fails with what is in `failures` first."""

     def __init__( self , cards , failures=() , page=500 ):
          super().__init__( ( "127.0.0.1" , 0 ) , Handler )
          self.cards , self.failures , self.page = cards , list( failures ) , page
          self.requests = []

     def answer( self , request ):
          self.requests.append( request )
          given = request[ "input" ]
          if request[ "verb" ] == "docs.list":
               start = int( given.get( "cursor" , 0 ) )
               end = start + self.page
               more = str( end ) if end < len( self.cards ) else ""
               return 200 , { "result": { "items": self.cards[ start:end ] , "next": more } }
          if self.failures:
               status , error = self.failures.pop( 0 )
               return status , { "error": error }
          for change in given[ "changes" ]:
               found = next( one for one in self.cards if one[ "id" ] == change[ "input" ][ "id" ] )
               found[ "data" ].update( change[ "input" ][ "fields" ] )
          return 200 , { "result": { "results": [] } }

     def batches( self ):
          return [ one[ "input" ][ "changes" ] for one in self.requests if one[ "verb" ] == "docs.batch" ]

     def order( self , wanted="todo" ):
          there = [ one for one in self.cards if one[ "data" ][ "list" ] == wanted ]
          return [ one[ "id" ] for one in sorted( there , key=lambda one: one[ "data" ][ "order" ] ) ]


class Handler( BaseHTTPRequestHandler ):
     def do_POST( self ):
          request = json.loads( self.rfile.read( int( self.headers[ "Content-Length" ] ) ) )
          status , answer = self.server.answer( request )
          body = json.dumps( { "status": status , "request_id": request[ "request_id" ] } | answer ).encode()
          self.send_response( status )
          self.send_header( "Content-Length" , str( len( body ) ) )
          self.end_headers()
          self.wfile.write( body )

     def log_message( self , *_ ):
          pass


CHANGED = ( 412 , { "code": "changed" , "message": "It changed." , "details": { "index": 0 } } )


class SortList( unittest.TestCase ):
     def call( self , given , cards=() , **options ):
          host = PretendHost( list( cards ) , **options )
          self.addCleanup( host.server_close )
          self.addCleanup( host.shutdown )
          Thread( target=host.serve_forever , args=( 0.01 , ) , daemon=True ).start()
          context = {
               "address": f"http://127.0.0.1:{host.server_port}/_host/api" ,
               "key": "a-key" ,
               "request_id": "a-request" ,
               "action_id": "an-action" ,
          }
          text = json.dumps( { "input": given , "context": context } ) + "\n"
          done = subprocess.run( [ MAIN ] , input=text , capture_output=True , text=True , timeout=20 )
          self.assertEqual( ( done.returncode , done.stderr ) , ( 0 , "" ) )
          return host , json.loads( done.stdout )

     def test_by_title( self ):
          cards = [ card( "a" , "pears" , 1 ) , card( "b" , "Apples" , 2 ) , card( "c" , "milk" , 3 ) ]
          cards.append( card( "d" , "Aa" , 1 , wanted="done" ) )
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards )
          self.assertEqual( answer , { "result": { "moved": 3 } } )
          self.assertEqual( host.order() , [ "b" , "c" , "a" ] )
          self.assertEqual( cards[ 3 ][ "data" ][ "order" ] , 1 )
          for request in host.requests:
               names = [ request[ name ] for name in ( "key" , "request_id" , "action_id" ) ]
               self.assertEqual( names , [ "a-key" , "a-request" , "an-action" ] )
          [ batch ] = host.batches()
          self.assertEqual( { one[ "input" ][ "base_revision" ] for one in batch } , { 7 } )

     def test_finished_last_and_ties_stay( self ):
          cards = [ card( "a" , "z" , 1 , True ) , card( "c" , "y" , 2 ) , card( "b" , "x" , 2 ) , card( "d" , "w" , 3 , True ) ]
          host , answer = self.call( { "list": "todo" , "by": "done" } , cards )
          self.assertEqual( host.order() , [ "b" , "c" , "a" , "d" ] )
          self.assertEqual( answer , { "result": { "moved": 4 } } )

     def test_only_what_changes_is_written( self ):
          cards = [ card( "a" , "a" , 1024 ) , card( "b" , "c" , 2048 ) , card( "c" , "b" , 3072 ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards )
          self.assertEqual( answer , { "result": { "moved": 2 } } )
          self.assertEqual( [ one[ "input" ][ "id" ] for one in host.batches()[ 0 ] ] , [ "c" , "b" ] )

     def test_nothing_to_move( self ):
          for cards in ( [] , [ card( "a" , "a" , 0.5 ) , card( "b" , "b" , 0.75 ) ] ):
               host , answer = self.call( { "list": "todo" , "by": "title" } , cards )
               self.assertEqual( ( answer , host.batches() ) , ( { "result": { "moved": 0 } } , [] ) )

     def test_every_part_of_the_docs_is_read( self ):
          cards = [ card( f"k{number}" , f"{9 - number}" , number ) for number in range( 1 , 8 ) ]
          host , _ = self.call( { "list": "todo" , "by": "title" } , cards , page=3 )
          self.assertEqual( host.order() , [ f"k{number}" for number in range( 7 , 0 , -1 ) ] )

     def test_more_cards_than_fit_in_one_batch( self ):
          cards = [ card( f"k{number:04}" , f"{9999 - number}" , number ) for number in range( 1 , 1202 ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards )
          self.assertEqual( answer , { "result": { "moved": 1201 } } )
          self.assertEqual( [ len( batch ) for batch in host.batches() ] , [ 500 , 500 , 201 ] )
          self.assertEqual( host.order() , [ f"k{number:04}" for number in range( 1201 , 0 , -1 ) ] )

     def test_a_card_without_a_number( self ):
          cards = [ card( "a" , "b" , 1 ) , card( "b" , "a" , "x" ) , card( "c" , "c" , None ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards )
          self.assertEqual( ( answer , host.order() ) , ( { "result": { "moved": 3 } } , [ "b" , "a" , "c" ] ) )

     def test_tries_again_after_a_change( self ):
          cards = [ card( "a" , "b" , 1 ) , card( "b" , "a" , 2 ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards , failures=[ CHANGED ] * 2 )
          self.assertEqual( ( answer , host.order() ) , ( { "result": { "moved": 2 } } , [ "b" , "a" ] ) )
          self.assertEqual( len( host.requests ) , 6 )

     def test_busy_after_three_tries( self ):
          cards = [ card( "a" , "b" , 1 ) , card( "b" , "a" , 2 ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards , failures=[ CHANGED ] * 9 )
          self.assertEqual( ( answer[ "error" ][ "code" ] , answer[ "error" ][ "status" ] ) , ( "busy" , 409 ) )
          self.assertEqual( len( host.batches() ) , 3 )

     def test_other_errors_are_passed_on( self ):
          error = { "code": "too_big" , "message": "Too many." , "details": { "limit": 500 } }
          cards = [ card( "a" , "b" , 1 ) , card( "b" , "a" , 2 ) ]
          host , answer = self.call( { "list": "todo" , "by": "title" } , cards , failures=[ ( 413 , error ) ] )
          self.assertEqual( answer , { "error": error | { "status": 413 } } )
          self.assertEqual( len( host.batches() ) , 1 )

     def test_bad_input( self ):
          for given , field in [
               ( {} , "list" ) ,
               ( { "list": 3 , "by": "title" } , "list" ) ,
               ( { "list": "todo" } , "by" ) ,
               ( { "list": "todo" , "by": [ "title" ] } , "by" ) ,
          ]:
               host , answer = self.call( given )
               self.assertEqual( answer[ "error" ][ "code" ] , "bad_input" )
               self.assertEqual( answer[ "error" ][ "details" ] , { "field": field } )
               self.assertEqual( host.requests , [] )


if __name__ == "__main__":
     unittest.main()
