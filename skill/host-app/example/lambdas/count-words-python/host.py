"""Everything that talks to the host. The rest of the lambda never sees how."""

import json
import urllib.error
import urllib.request


class Failure( Exception ):
	"""An error for the caller, in the form that the host takes."""

	def __init__( self , status , code , message , details=None ):
		super().__init__( message )
		self.error = { "status": status , "code": code , "message": message }
		if details:
			self.error[ "details" ] = details


class Host:
	def __init__( self , context ):
		self.context = context

	def send( self , verb , given ):
		"""Uses a verb of the host and gives its result."""
		body = { name: self.context[ name ] for name in ( "key" , "request_id" , "action_id" ) }
		request = urllib.request.Request(
			self.context[ "address" ] ,
			data=json.dumps( body | { "verb": verb , "input": given } ).encode() ,
			headers={ "Content-Type": "application/json" } ,
		)
		try:
			with urllib.request.urlopen( request ) as answer:
				envelope = json.load( answer )
		except urllib.error.HTTPError as answer:
			envelope = json.load( answer )
		if "error" in envelope:
			error = envelope[ "error" ]
			raise Failure( envelope[ "status" ] , error[ "code" ] , error[ "message" ] , error.get( "details" ) )
		return envelope[ "result" ]

	def list( self , collection ):
		"""Gives every doc of a collection that this call can open."""
		docs , given = [] , { "collection": collection , "limit": 500 }
		while True:
			part = self.send( "docs.list" , given )
			docs += part[ "items" ]
			if not part[ "next" ]:
				return docs
			given[ "cursor" ] = part[ "next" ]
