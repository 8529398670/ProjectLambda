"""Makes times.json: made-up schedules with their next time, found by going through every minute.

It shares nothing with the host, which works them out from the changes of the clock. Run it with
`python3 tests/alike/times.py` when the rules for times change.
"""

import json
import random
from datetime import datetime , timedelta , timezone
from pathlib import Path
from zoneinfo import ZoneInfo

ZONES = [
	"UTC" , "America/New_York" , "America/Los_Angeles" , "America/Chicago" , "America/St_Johns" ,
	"America/Santiago" , "America/Sao_Paulo" , "Europe/Berlin" , "Europe/London" , "Europe/Dublin" ,
	"Asia/Tokyo" , "Asia/Kolkata" , "Asia/Kathmandu" , "Asia/Tehran" , "Australia/Lord_Howe" ,
	"Australia/Sydney" , "Pacific/Auckland" , "Pacific/Chatham" , "Pacific/Apia" , "Atlantic/Azores" ,
]
EACH = 260
MONTHS = "jan feb mar apr may jun jul aug sep oct nov dec".split()
DAYS = "sun mon tue wed thu fri sat".split()
MINUTE = timedelta( minutes=1 )
LONGEST = 500 * 24 * 60


def numbers( text , least , most , names ):
	def number( part ):
		return names.index( part ) + least if part in names else int( part )

	found = set()
	for part in text.split( "," ):
		span , _ , step = part.partition( "/" )
		if span == "*":
			low , high = least , most
		else:
			low , _ , high = span.partition( "-" )
			low = number( low )
			high = number( high ) if high else low
		found.update( range( low , high + 1 , int( step or 1 ) ) )
	return found


def read( cron ):
	minute , hour , day , month , weekday = cron.split()
	sets = (
		numbers( minute , 0 , 59 , [] ) , numbers( hour , 0 , 23 , [] ) , numbers( day , 1 , 31 , [] ) ,
		numbers( month , 1 , 12 , MONTHS ) , { one % 7 for one in numbers( weekday , 0 , 7 , DAYS ) } ,
	)
	return sets , day.startswith( "*" ) or weekday.startswith( "*" )


def fits( sets , both , wall ):
	minutes , hours , days , months , weekdays = sets
	if wall.minute not in minutes or wall.hour not in hours or wall.month not in months:
		return False
	day , weekday = wall.day in days , ( wall.weekday() + 1 ) % 7 in weekdays
	return day and weekday if both else day or weekday


def next_time( cron , after , zone ):
	sets , both = read( cron )
	at = after.replace( second=0 ) + MINUTE
	before = ( at - MINUTE ).astimezone( zone ).replace( tzinfo=None )
	for _ in range( LONGEST ):
		wall = at.astimezone( zone )
		plain = wall.replace( tzinfo=None )
		# What the wall skipped since the last minute counts now.
		skipped = before + MINUTE
		while skipped < plain:
			if fits( sets , both , skipped ):
				return at
			skipped += MINUTE
		if fits( sets , both , plain ) and ( wall.fold == 0 or len( sets[ 1 ] ) == 24 ):
			return at
		before , at = plain , at + MINUTE
	return False


def field( least , most , names , any_of ):
	kind = random.random()
	if kind < any_of:
		return "*"
	if kind < any_of + 0.1:
		return f"*/{random.randint(2, max(2, most // 2))}"
	one = random.randint( least , most )
	if kind < any_of + 0.2:
		high = random.randint( one , most )
		step = random.choice( [ "" , f"/{random.randint(1, 5)}" ] )
		return f"{one}-{high}{step}"
	if kind < any_of + 0.3:
		return ",".join( str( random.randint( least , most ) ) for _ in range( random.randint( 2 , 4 ) ) )
	return random.choice( names ) if names and random.random() < 0.4 else str( one )


def changes( zone ):
	at , found = datetime( 2024 , 1 , 1 , tzinfo=timezone.utc ) , []
	while at.year < 2028:
		later = at + timedelta( hours=1 )
		if at.astimezone( zone ).utcoffset() != later.astimezone( zone ).utcoffset():
			found.append( at )
		at = later
	return found


def main():
	random.seed( 7 )
	found = {}
	for name in ZONES:
		zone , cases = ZoneInfo( name ) , []
		near = changes( zone )
		while len( cases ) < EACH:
			start = datetime( 2024 , 1 , 1 , tzinfo=timezone.utc )
			after = start + timedelta( seconds=random.randint( 0 , 4 * 365 * 24 * 3600 ) )
			hour = field( 0 , 23 , [] , 0.3 )
			if near and random.random() < 0.6:
				after = random.choice( near ) + timedelta( seconds=random.randint( -26 * 3600 , 4 * 3600 ) )
				hour = random.choice( [ "*" , "0" , "1" , "2" , "3" , "1-3" , "2,3" , "*/2" , "0-23" ] )
			cron = " ".join( [
				field( 0 , 59 , [] , 0.1 ) , hour , field( 1 , 31 , [] , 0.7 ) ,
				field( 1 , 12 , MONTHS , 0.8 ) , field( 0 , 7 , DAYS , 0.6 ) ,
			])
			found_at = next_time( cron , after , zone )
			# One that is too far away for going through every minute.
			if found_at is not False:
				write = "%Y-%m-%dT%H:%M:%SZ"
				cases.append( [ cron , after.strftime( write ) , found_at.astimezone( timezone.utc ).strftime( write ) ] )
		found[ name ] = cases
	lines = ",\n".join(
		f"\t{json.dumps(name)}: [\n" + ",\n".join( f"\t\t{json.dumps(case)}" for case in cases ) + "\n\t]"
		for name , cases in found.items()
	)
	Path( __file__ ).with_name( "times.json" ).write_text( "{\n" + lines + "\n}\n" )


main()
