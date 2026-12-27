// What one version of a list says, and what follows from it: who has a doc besides its owner, and
// what each may do. The rules are those of src/lists/text.rs, and tests/alike/lists.json checks
// both. The host keeps the lists and is not believed about them.
class WrongList extends Error {
	constructor( code , message = code ) {
		super( message );
		this.code = code;
	}
}

const ListText = {
	RIGHTS: [ "read" , "add" , "change" ],
	MOST_MEMBERS: 1000,

	// read gives what a text says, if everything that it says about itself is right.
	read( text ) {
		const bad = ( message ) => { throw new WrongList( "bad" , message ); };
		let list;
		try { list = JSON.parse( text ); } catch { bad( "this is no list" ); }
		// So nothing is in it twice, and no other program reads something else in it.
		if ( !this.isObject( list ) || JSON.stringify( list ) !== text ) bad( "this is no list" );
		const { id , kind , number , previous , secret , members } = list;
		this.only( list , [ "id" , "kind" , "number" , "previous" , "secret" , "members" ] );
		if ( !this.isId( id ) || ![ "list" , "group" ].includes( kind ) || !this.isObject( secret ) || !Array.isArray( members ) ) bad( "this is no list" );
		this.only( secret , [ "number" , "check" , "box" ] );
		const isNumber = ( value ) => Number.isSafeInteger( value ) && value > 0;
		if ( !isNumber( number ) || !isNumber( secret.number ) || secret.number > number ) bad( "the numbers of the list are not right" );
		if ( number > 1 ? typeof previous !== "string" : ( previous ?? null ) !== null ) bad( "the numbers of the list are not right" );
		if ( !this.isBytes( secret.check , 32 ) || !this.isBytes( secret.box , 1216 ) ) bad( "the keys of the list are not good" );
		if ( members.length > this.MOST_MEMBERS ) bad( "too many are on the list" );
		const seen = new Set();
		for ( const member of members ) {
			this.readMember( member , kind );
			const who = this.whoOf( member );
			if ( seen.has( who ) ) bad( "someone is on the list twice" );
			seen.add( who );
		}
		if ( !members.some( ( { manages } ) => manages ) ) throw new WrongList( "no_manager" );
		return list;
	},

	readMember( member , kind ) {
		const bad = ( message ) => { throw new WrongList( "bad" , message ); };
		if ( !this.isObject( member ) ) bad( "this is no member" );
		this.only( member , [ "account" , "group" , "can" , "manages" , "until" ] );
		const { account , group , can , manages = false , until } = member;
		const isGroup = account === undefined;
		if ( !this.isId( account ?? group ) || !isGroup && group !== undefined ) bad( "a member is a person or a group" );
		if ( !this.RIGHTS.includes( can ) || typeof manages !== "boolean" ) bad( "this is no right" );
		if ( until !== undefined && !this.isTime( until ) ) bad( "this is no time" );
		if ( isGroup && kind === "group" ) bad( "a group cannot have a group in it" );
		if ( manages && ( isGroup || until !== undefined || can !== "change" ) ) bad( "only a person who can change everything manages a list" );
	},

	isObject( value ) {
		return typeof value === "object" && value !== null && !Array.isArray( value );
	},

	only( value , names ) {
		if ( Object.keys( value ).some( ( name ) => !names.includes( name ) ) ) throw new WrongList( "bad" , "it has something that is not known" );
	},

	isId( value ) {
		return typeof value === "string" && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test( value );
	},

	isTime( value ) {
		if ( typeof value !== "string" || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test( value ) ) return false;
		const time = new Date( value );
		return !Number.isNaN( time.getTime() ) && time.toISOString() === value.replace( "Z" , ".000Z" );
	},

	isBytes( value , size ) {
		if ( typeof value !== "string" ) return false;
		try { return Crypt.fromBase64( value ).length === size; } catch { return false; }
	},

	// whoOf gives who a member is, as text.
	whoOf( { account , group } ) {
		return account ? `account ${account}` : `group ${group}`;
	},

	member( list , who ) {
		return list.members.find( ( member ) => this.whoOf( member ) === who );
	},

	isManagedBy( list , account ) {
		return this.member( list , `account ${account}` )?.manages === true;
	},

	// follows throws if a version cannot come right after the one before when `signer` signed it.
	// Whoever calls it checks the signature itself. An account of the owner can give a list to one
	// of its people, for when nobody is left who manages it.
	follows( list , before , signer , isOwner = false ) {
		const bad = ( message ) => { throw new WrongList( "bad" , message ); };
		const isManager = this.isManagedBy( before?.list ?? list , signer );
		if ( !before ) {
			if ( list.number !== 1 ) bad( "the first version is not number 1" );
			if ( !isManager ) throw new WrongList( "not_allowed" );
			return;
		}
		const old = before.list;
		if ( list.number <= old.number ) throw new WrongList( "too_late" );
		if ( list.number !== old.number + 1 || list.previous !== Crypt.hashText( before.text ) || list.id !== old.id || list.kind !== old.kind ) bad( "the list does not follow the one before" );
		const isSame = this.isSame( list.secret , old.secret );
		const isNew = list.secret.number === old.secret.number + 1 && list.secret.check !== old.secret.check && list.secret.box !== old.secret.box;
		if ( !isSame && !isNew ) bad( "the secret does not follow the one before" );
		if ( isManager || isSame && ( this.isLeaving( list , old , signer ) || isOwner && this.isHandedOn( list , old ) ) ) return;
		throw new WrongList( "not_allowed" );
	},

	// isLeaving says whether an account takes itself off, and changes nothing else.
	isLeaving( list , old , account ) {
		const rest = old.members.filter( ( member ) => this.whoOf( member ) !== `account ${account}` );
		return rest.length === old.members.length - 1 && rest.length === list.members.length && rest.every( ( member , at ) => this.isSameMember( member , list.members[ at ] ) );
	},

	// isHandedOn says whether nothing is new but that one of its people manages it.
	isHandedOn( list , old ) {
		if ( list.members.length !== old.members.length ) return false;
		const other = list.members.map( ( member , at ) => [ member , old.members[ at ] ] ).filter( ( [ one , before ] ) => !this.isSameMember( one , before ) );
		return other.length === 1 && this.whoOf( other[ 0 ][ 0 ] ) === this.whoOf( other[ 0 ][ 1 ] ) && other[ 0 ][ 0 ].manages === true;
	},

	isSame( one , other ) {
		return one.number === other.number && one.check === other.check && one.box === other.box;
	},

	isSameMember( one , other ) {
		return this.whoOf( one ) === this.whoOf( other ) && one.can === other.can && ( one.manages ?? false ) === ( other.manages ?? false ) && one.until === other.until;
	},

	// needsNewSecret says whether someone who had the secret is off the list, and could still open
	// what is written.
	needsNewSecret( list , before ) {
		return this.isSame( list.secret , before.secret ) && before.members.some( ( member ) => !this.member( list , this.whoOf( member ) ) );
	},

	isOver( { until } , now ) {
		return until !== undefined && Date.parse( until ) <= now;
	},

	// rights gives what an account may do at a time, or null. `group` gives a group that is on
	// the list. Whoever is on it in two ways has the greater right, and nobody has more through a
	// group than they have in it.
	rights( list , account , now , group ) {
		let [ most , manages ] = [ -1 , false ];
		for ( const member of list.members ) {
			if ( this.isOver( member , now ) ) continue;
			let can = this.RIGHTS.indexOf( member.can );
			if ( member.group ) {
				const inGroup = group( member.group );
				const own = inGroup && this.member( inGroup , `account ${account}` );
				if ( !own || this.isOver( own , now ) ) continue;
				can = Math.min( can , this.RIGHTS.indexOf( own.can ) );
			} else if ( member.account !== account ) continue;
			most = Math.max( most , can );
			manages ||= member.manages === true;
		}
		return most < 0 ? null : { can: this.RIGHTS[ most ] , manages };
	},
};
