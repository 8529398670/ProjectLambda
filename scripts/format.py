#!/usr/bin/env python3
"""Formats the Rust, Python and JavaScript of this repo, and checks every indent.

    f( a , b )        a space inside every bracket and on both sides of a comma
    rows[ 0 ]         the same for indexes, types and attributes
    { "a": 1 }        and for braces
    f()  []  {}       an empty pair stays closed
    });               and so do brackets that close together at the start of a line,
                      unless .editorconfig says closing_brackets = spaced: } );
    f( a , key=1 )    in Python, a keyword argument keeps a tight =

Rust goes through rustfmt first, which decides the lines and the indent and has
no setting for this spacing. Python and JavaScript keep their lines, and in
JavaScript a comma at the end of a line has no space before it. Only the space between two
tokens on one line changes, never a string or a comment.

Every indent is made of tabs, shown 5 wide, in JavaScript, CSS and HTML too.
Spaces become tabs, 5 for each. An indent that is not a whole number of them is
reported, because only its writer knows how deep it belongs.

    scripts/format.py            formats every file
    scripts/format.py --check    changes nothing, and lists what is not formatted

With a folder after that, it does the files of the repo there, such as one with apps.
"""

import io
import re
import subprocess
import sys
import tokenize
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path( __file__ ).resolve().parent.parent
PAIRS = { "(": ")" , "[": "]" , "{": "}" }
CLOSING = set( PAIRS.values() )
# Formatting again can move a line inside a macro, which rustfmt measures with
# its spaces. It settles after one or two rounds.
ROUNDS = 5
# What .editorconfig can say of brackets that close together at the start of a line.
CLOSING_STYLES = ( "together" , "spaced" )
INDENT = 5

RUST = re.compile(
	r"""
      (?P<space>[ \t]+)
    | (?P<line>\n)
    | (?P<comment>//[^\n]*|/\*.*?\*/)
    | (?P<raw>\b[bc]?r(?P<hashes>\#*)".*?"(?P=hashes))
    | (?P<string>(?:\b[bc])?"(?:\\.|[^"\\])*")
    | (?P<char>(?:\bb)?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'\n])')
    | (?P<word>'?\w+)
    | (?P<sign>.)
    """ ,
	re.DOTALL | re.VERBOSE ,
)


# A "/" after one of these starts a regular expression, and after any other word
# it divides.
BEFORE_REGEX = { "return" , "typeof" , "case" , "in" , "of" , "do" , "else" , "void" , "delete" , "throw" , "new" , "await" , "yield" }
JAVASCRIPT = re.compile(
	r"""
       (?P<space>[ \t]+)
     | (?P<line>\n)
     | (?P<comment>//[^\n]*|/\*.*?\*/)
     | (?P<string>"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')
     | (?P<word>[\w$\#]+)
     | (?P<sign>.)
     """ ,
	re.DOTALL | re.VERBOSE ,
)
REGEX = re.compile( r"/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\[\n])+/\w*" )


def closing_style( root ):
	"""The closing_brackets of the .editorconfig in a folder. Editors skip a setting they do not know."""
	path = root / ".editorconfig"
	found = re.findall( r"^[ \t]*closing_brackets[ \t]*=[ \t]*(.*?)[ \t]*$" , path.read_text( encoding="utf-8" ) , re.MULTILINE ) if path.is_file() else []
	style = found[ -1 ] if found else CLOSING_STYLES[ 0 ]
	if style not in CLOSING_STYLES:
		sys.exit( f"error: closing_brackets in {path} is \"{style}\", and has to be one of: {', '.join( CLOSING_STYLES )}" )
	return style


is_together = True  # set by main, from closing_style


def gap( before , after ):
	"""The space wanted between two signs, or None to keep what is there."""
	if before in PAIRS:
		return "" if PAIRS[ before ] == after else " "
	if before == "," or after == "," or after in CLOSING:
		return " "
	return None


def rust_tokens( text ):
	"""Every token but the space, as its kind, its text and the space before it."""
	tokens , space = [] , ""
	for match in RUST.finditer( text ):
		if match[ "space" ]:
			space = match[ 0 ]
			continue
		kind = "raw" if match[ "raw" ] else match.lastgroup
		tokens.append( ( kind , match[ 0 ] , space ) )
		space = ""
	return tokens


def template_end( text , at ):
	"""Where the template that starts at `at` ends, with any template inside it."""
	depth , at = 0 , at + 1
	while at < len( text ):
		if text[ at ] == "\\":
			at += 1
		elif text[ at ] == "`" and depth == 0:
			return at + 1
		elif text[ at ] == "`":
			at = template_end( text , at ) - 1
		elif depth and text[ at ] in "\"'":
			at = JAVASCRIPT.match( text , at ).end() - 1
		elif text.startswith( "${" , at ) or depth and text[ at ] == "{":
			depth += 1
			at += text[ at ] == "$"
		elif depth and text[ at ] == "}":
			depth -= 1
		at += 1
	raise ValueError( "a template does not end" )


def javascript_tokens( text ):
	"""As rust_tokens. A template is one token, so the code inside it stays as it is written."""
	tokens , space , at = [] , "" , 0
	last_kind , last = "line" , ""
	while at < len( text ):
		match = JAVASCRIPT.match( text , at )
		kind , token = match.lastgroup , match[ 0 ]
		if token == "`":
			kind , token = "string" , text[ at:template_end( text , at ) ]
		elif token == "/" and not ( last_kind == "string" or last in ( ")" , "]" , "}" ) or last_kind == "word" and last not in BEFORE_REGEX ):
			found = REGEX.match( text , at )
			if not found:
				raise ValueError( f"line {text.count( chr( 10 ) , 0 , at ) + 1}: a regular expression does not end" )
			kind , token = "string" , found[ 0 ]
		at += len( token )
		if kind == "space":
			space = token
			continue
		tokens.append( ( kind , token , space ) )
		space = ""
		if kind not in ( "line" , "comment" ):
			last_kind , last = kind , token
	return tokens


def space_rust( text ):
	return space_signs( text , rust_tokens )


def format_javascript( text ):
	spaced = space_signs( text , javascript_tokens )
	tokens , out = javascript_tokens( spaced ) , []
	for index , ( kind , token , space ) in enumerate( tokens ):
		ends_line = index + 1 == len( tokens ) or tokens[ index + 1 ][ 0 ] in ( "line" , "comment" )
		starts_line = index == 0 or tokens[ index - 1 ][ 0 ] == "line"
		if ( kind , token ) == ( "sign" , "," ) and ends_line and not starts_line:
			space = ""
		out += [ space , token ]
	return "".join( out )


def space_signs( text , split ):
	out , last_kind , last = [] , "line" , ""
	only_closed = True  # whether the line has had nothing but closing brackets
	for kind , token , space in split( text ):
		closes = kind == "sign" and token in CLOSING
		if last_kind != "line" and kind not in ( "line" , "comment" ):
			wanted = gap( last if last_kind == "sign" else "" , token if kind == "sign" else "" )
			space = space if wanted is None else wanted
			if is_together and only_closed and closes:
				space = ""
		out += [ space , token ]
		only_closed = kind == "line" or only_closed and closes
		last_kind , last = kind , token
	spaced = "".join( out )
	if [ t[ :2 ] for t in split( spaced ) ] != [ t[ :2 ] for t in split( text ) ]:
		raise ValueError( "spacing would change its tokens" )
	return spaced


def format_rust( text ):
	command = [ "rustfmt" , "--edition" , "2024" , "--config-path" , str( ROOT ) ]
	for _ in range( ROUNDS ):
		done = subprocess.run( command , input=text , capture_output=True , text=True )
		if done.returncode:
			raise ValueError( done.stderr.strip() )
		spaced = space_rust( done.stdout )
		if spaced == text:
			return text
		text = spaced
	raise ValueError( f"still changes after {ROUNDS} rounds" )


def python_tokens( text ):
	return list( tokenize.generate_tokens( io.StringIO( text ).readline ) )


def format_python( text ):
	tokens , lines = python_tokens( text ) , text.splitlines( keepends=True )
	skipped = { tokenize.COMMENT , tokenize.NL , tokenize.NEWLINE , tokenize.ENDMARKER }
	edits , in_string = [] , 0
	for before , after in zip( tokens , tokens[ 1: ] ):
		# The code inside an f-string stays as it is written.
		in_string += tokenize.tok_name[ before.type ] in ( "FSTRING_START" , "TSTRING_START" )
		in_string -= tokenize.tok_name[ before.type ] in ( "FSTRING_END" , "TSTRING_END" )
		if in_string or before.end[ 0 ] != after.start[ 0 ] or after.type in skipped:
			continue
		signs = [ token.string if token.type == tokenize.OP else "" for token in ( before , after ) ]
		wanted = gap( *signs )
		if is_together and signs[ 1 ] in CLOSING and not lines[ before.end[ 0 ] - 1 ][ :before.end[ 1 ] ].strip( " \t)]}" ):
			wanted = ""
		if wanted is not None:
			edits.append( ( before.end[ 0 ] - 1 , before.end[ 1 ] , after.start[ 1 ] , wanted ) )
	for row , start , end , wanted in reversed( edits ):
		lines[ row ] = lines[ row ][ :start ] + wanted + lines[ row ][ end: ]
	spaced = "".join( lines )
	if [ t[ :2 ] for t in python_tokens( spaced ) ] != [ t[ :2 ] for t in tokens ]:
		raise ValueError( "spacing would change its tokens" )
	return spaced


def token_indents( text , split ):
	"""The number of each line that does not start in a string or comment."""
	row , starts = 1 , True
	for kind , token , _ in split( text ):
		if starts and kind != "line":
			yield row
		starts = kind == "line"
		row += token.count( "\n" )


def rust_indents( text ):
	return token_indents( text , rust_tokens )


def javascript_indents( text ):
	return token_indents( text , javascript_tokens )


def python_indents( text ):
	skipped = { tokenize.NL , tokenize.NEWLINE , tokenize.INDENT , tokenize.DEDENT , tokenize.ENDMARKER }
	last = 0
	for token in python_tokens( text ):
		if token.start[ 0 ] > last and token.type not in skipped:
			yield token.start[ 0 ]
		last = max( last , token.end[ 0 ] if token.type not in skipped else 0 )


def web_indents( text ):
	in_comment = False
	for row , line in enumerate( text.split( "\n" ) , 1 ):
		if line.strip() and not in_comment:
			yield row
		for mark in re.findall( r"^\s*/\*|^\s*<!--|\*/|-->" , line ):
			in_comment = mark not in ( "*/" , "-->" )


def use_tabs( text , rows ):
	"""Makes tabs of the spaces that these lines start with. What is less than one tab stays."""
	lines = text.split( "\n" )
	for row in rows:
		rest = lines[ row - 1 ].lstrip( " \t" )
		indent = lines[ row - 1 ][ :len( lines[ row - 1 ] ) - len( rest ) ]
		tabs , spaces = divmod( len( indent.replace( "\t" , " " * INDENT ) ) , INDENT )
		lines[ row - 1 ] = "\t" * tabs + " " * spaces + rest
	return "\n".join( lines )


def style( path ):
	"""What formats a file, if anything, and what finds its indents. None for other files."""
	if "vendor" in path.parts:
		return None
	if path.suffix == ".rs":
		return format_rust , rust_indents
	if path.suffix == ".js":
		return format_javascript , javascript_indents
	if path.suffix in ( ".css" , ".html" ):
		return None , web_indents
	# A lambda in Python is only known by its first line.
	if path.suffix == ".py" or path.name == "main" and b"python" in path.read_bytes().split( b"\n" )[ 0 ]:
		return format_python , python_indents
	return None


def format_file( root , path , check ):
	"""Formats one file. Gives what is still wrong with it, a line for each."""
	found = style( path )
	if not found:
		return []
	work , indents = found
	name , text = path.relative_to( root ) , path.read_text( encoding="utf-8" )
	try:
		done = work( text ) if work else text
		rows = list( indents( done ) )
		done = use_tabs( done , rows )
		lines = done.split( "\n" )
		wrong = [ f"{name}:{row}: its indent is not only tabs" for row in rows if lines[ row - 1 ].lstrip( "\t" ).startswith( " " ) ]
	except ( ValueError , SyntaxError , tokenize.TokenError ) as error:
		return [ f"{name}: {error}" ]
	if done != text and check:
		wrong.append( f"{name}: not formatted, run scripts/format.py" )
	elif done != text:
		path.write_text( done , encoding="utf-8" )
	return wrong


def main():
	global is_together
	words = sys.argv[ 1: ]
	is_check = words[ :1 ] == [ "--check" ]
	folders = words[ is_check: ]
	if len( folders ) > 1 or any( folder.startswith( "-" ) for folder in folders ):
		sys.exit( __doc__ )
	root = Path( folders[ 0 ] ).resolve() if folders else ROOT
	is_together = closing_style( root ) == "together"
	listed = [ "git" , "ls-files" , "-z" , "--cached" , "--others" , "--exclude-standard" ]
	found = subprocess.run( listed , cwd=root , capture_output=True , text=True )
	if found.returncode != 0:
		sys.exit( f"error: {root} is not in a Git repo" )
	names = found.stdout
	paths = [ root / name for name in names.split( "\0" ) if name and ( root / name ).is_file() ]
	with ThreadPoolExecutor( 4 ) as pool:
		found = pool.map( lambda path: format_file( root , path , is_check ) , paths )
		problems = [ line for lines in found for line in lines ]
	if problems:
		sys.exit( "\n".join( problems ) )


if __name__ == "__main__":
	main()
