// The lists that an account is on, as this tab knows them: every version checked against the one
// before, and the secrets opened. The host keeps them and is not believed about them.
class SharedLists {
	// How many are asked for at once.
	static MOST = 500;
	// How often a change starts over because somebody was faster.
	static TRIES = 10;

	// With `isApart` they come out of a file, and nothing is remembered of them.
	constructor( account , isApart = false ) {
		// `lists` has { versions , secrets , said } by UUID. A version is { list , text , hash , by }
		// at the place of its number, and `secrets` has those that are open, by number.
		Object.assign( this , { account , isApart , lists: new Map() , loading: Promise.resolve() } );
	}

	bad( id ) {
		return new HostError( 500 , { code: "bad_list" , message: "The host gave a list that is not right." , source: "host" , details: { list: id } } );
	}

	newest( id ) {
		return this.lists.get( id )?.versions.at( -1 )?.list ?? null;
	}

	number( id ) {
		return this.newest( id )?.number ?? 0;
	}

	// load gets the lists of `wanted`, which has { id , number }, up to those numbers at least. With
	// `fresh` it asks in any case. One that the host does not give is not there after that.
	load( ask , wanted , fresh = false ) {
		const work = async () => {
			const missing = new Map( wanted.filter( ( { id , number } ) => fresh || this.number( id ) < number || !this.lists.has( id ) ).map( ( one ) => [ one.id , one ] ) );
			if ( missing.size === 0 ) return;
			const groups = await this.read( ask , [ ...missing.keys() ] );
			// Their secrets can be sealed for a group, and it says who is in it.
			await this.read( ask , [ ...groups ].filter( ( id ) => !missing.has( id ) ) );
			for ( const { id , number } of missing.values() ) if ( this.lists.has( id ) && this.number( id ) < number ) throw this.bad( id );
		};
		const done = this.loading.then( work );
		this.loading = done.catch( () => {} );
		return done;
	}

	// read gives the groups that are on the lists.
	async read( ask , ids ) {
		const groups = new Set();
		for ( let at = 0; at < ids.length; at += SharedLists.MOST ) {
			const some = ids.slice( at , at + SharedLists.MOST );
			const lists = some.map( ( id ) => ( { id , after: this.number( id ) } ) );
			const get = async () => ( await ask( "lists.read" , { lists } ) ).items;
			const items = await ( this.isApart || Visits.here ? get() : Kept.lists( this.account , lists , get ) );
			const given = new Map( items.map( ( item ) => [ item.id , item ] ) );
			await this.know( ask , [ ...given.values() ] );
			for ( const id of some ) {
				if ( !given.has( id ) ) this.lists.delete( id );
				for ( const { group } of this.newest( id )?.members ?? [] ) if ( group ) groups.add( group );
			}
		}
		return groups;
	}

	// know checks what the host gave and adds it to what is known.
	async know( ask , items ) {
		const wants = new Map();
		for ( const { by , key_number } of items.flatMap( ( { versions } ) => versions ) ) wants.set( by , [ ...wants.get( by ) ?? [] , key_number ] );
		if ( wants.size > 0 ) await Trust.of( this.account , ask , [ ...wants.keys() ] , wants );
		await Promise.all( items.map( async ( { id , name , due , versions , keys , older , ...more } ) => {
			const known = this.lists.get( id ) ?? { versions: [] , secrets: new Map() };
			const all = [ ...known.versions ];
			for ( const one of versions ) all.push( await this.check( ask , id , one , all.at( -1 ) ) );
			if ( all.length === 0 ) throw this.bad( id );
			const seen = this.isApart || known.versions.length > 0 ? null : await Store.kept( "lists" , id );
			// An older version than this browser has seen, or another one.
			if ( seen && all[ seen.number - 1 ]?.hash !== seen.hash ) throw this.bad( id );
			const { hash , list: { number } } = all.at( -1 );
			if ( !this.isApart && versions.length > 0 && seen?.number !== number ) Store.keep( "lists" , id , { number , hash } );
			const secrets = all.at( -1 ).list.secret.number === known.versions.at( -1 )?.list.secret.number ? known.secrets : new Map();
			this.lists.set( id , { versions: all , secrets , said: { name , due , keys , older , no_keys: more.no_keys === true , opened_by_keys: more.opened_by_keys ?? [] } } );
		}));
	}

	async check( ask , id , { text , signature , by , key_number } , before ) {
		try {
			const list = ListText.read( text );
			// Nobody signs one that the host makes for docs that it can read. Nothing that is sealed
			// counts under it.
			if ( signature === "" && !before && list.id === id && list.number === 1 ) return { list , text , hash: Crypt.hashText( text ) , by , isHosts: true };
			if ( before?.isHosts ) throw new CannotOpen();
			const signer = await Trust.signerOf( this.account , ask , by , key_number );
			if ( list.id !== id || !signer || !await Crypt.check( signer , "list.text" , [ text ] , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
			ListText.follows( list , before , by , Trust.isOwner( this.account , by ) );
			return { list , text , hash: Crypt.hashText( text ) , by };
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			throw this.bad( id );
		}
	}

	// save makes the next version of a list, or a new one with that ID. `change` gives the members
	// from those that it has. There is a new secret if somebody is gone, if one is due,
	// or with `isShut`, which is for docs that the host could open until now. `also`
	// are those who are on it and did not get the secret yet. `isOpen` is for docs that the host can
	// read, where nobody has to be checked. `share` says what this gives to somebody, so that it can
	// be taken back, and `act` what it is a part of.
	async save( ask , { id , kind , name } , change , { also = [] , isOpen = false , isShut = false , share , act } = {} ) {
		for ( let left = SharedLists.TRIES; ; left-- ) {
			const before = this.lists.get( id )?.versions.at( -1 );
			const input = await this.write( ask , { id , kind , ...!before && { name } } , before , change( before?.list.members ?? [] ) , also , { isOpen , isShut } );
			try {
				await ask( "lists.save" , { ...input , ...share && { share } } , act );
				await this.load( ask , [ { id } ] , true );
				return this.newest( id );
			} catch ( error ) {
				if ( error.code !== "changed" || left === 0 ) throw error;
				// Another device has newer keys, or somebody changed the list first.
				this.keys = await Keys.of( this.account , true );
				if ( error.details.member ) Trust.accounts.delete( `${this.account} ${error.details.member}` );
				// A group that is only now put on the list can have a newer secret too.
				const groups = [ ...this.newest( id )?.members ?? [] , ...change( before?.list.members ?? [] ) ].filter( ( { group } ) => group ).map( ( { group } ) => group );
				await this.load( ask , [ ...new Set( [ id , ...groups ] ) ].map( ( id ) => ( { id } ) ) , true );
				// There is one that this account does not get to.
				if ( !before && !error.details.member && !error.details.key_number && !this.lists.has( id ) ) throw error;
			}
		}
	}

	async write( ask , { id , kind , name } , before , members , also , { isOpen , isShut } ) {
		const { newest: key_number , all } = this.keys;
		const old = before?.list;
		const list = { id , kind: old?.kind ?? kind , number: ( old?.number ?? 0 ) + 1 , previous: before?.hash ?? null , secret: old?.secret , members };
		const manages = !old || ListText.isManagedBy( old , this.account );
		const isNew = !old || manages && Boolean( isShut || this.lists.get( id ).said.due || ListText.needsNewSecret( list , old ) );
		let secret;
		if ( isNew ) {
			secret = Crypt.random( 32 );
			const { publicKey } = Crypt.boxPair( Crypt.subkey( secret , "list.box" ) );
			list.secret = { number: ( old?.secret.number ?? 0 ) + 1 , check: Crypt.base64( Crypt.subkey( secret , "list.check" ) ) , box: Crypt.base64( publicKey ) };
		} else if ( manages ) secret = this.secret( id , old.secret.number );
		const text = JSON.stringify( list );
		try {
			const { person } = await Trust.root( this.account );
			ListText.follows( ListText.read( text ) , before , this.account , person === null );
		} catch ( error ) {
			if ( !( error instanceof WrongList ) ) throw error;
			const said = { no_manager: "Somebody has to manage it." , not_allowed: "Only somebody who manages it can change it." }[ error.code ] ?? error.message;
			throw new HostError( error.code === "not_allowed" ? 403 : 400 , { code: error.code === "not_allowed" ? "not_allowed" : "bad_list" , message: said , source: "host" } );
		}
		const now = Date.now();
		// Whoever's time is over gets nothing of what comes after, until they have more time.
		const isIn = ( member ) => {
			const known = ListText.member( old , ListText.whoOf( member ) );
			return Boolean( known ) && !ListText.isOver( known , now );
		};
		const added = members.filter( ( member ) => !ListText.isOver( member , now ) && ( isNew || also.includes( member.account ?? member.group ) || !isIn( member ) ) );
		const input = { text , key_number , keys: await this.sealFor( ask , list , secret , added , isOpen ) , ...name && { name } };
		if ( isNew && old ) input.older = Crypt.base64( Crypt.seal( secret , "list.older" , [ id , old.secret.number ] , this.secret( id , old.secret.number ) ) );
		input.signature = Crypt.base64( await Crypt.sign( all.get( key_number ).signer , "list.text" , [ text ] ) );
		return input;
	}

	// sealFor seals a secret for members. Whoever has no keys yet waits for it. It does not seal for
	// somebody whom nobody has checked, nor for a group with a secret by somebody like that.
	async sealFor( ask , { id , secret: { number: secret } } , value , members , isOpen ) {
		for ( const { group } of members ) if ( group && !this.newest( group ) ) throw this.bad( group );
		const known = await Trust.of( this.account , ask , members.map( ( { account , group } ) => account ?? this.secretBy( group ) ) );
		const unchecked = [ ...known ].filter( ( [ , { state } ] ) => state === "new" ).map( ( [ id ] ) => id );
		if ( unchecked.length > 0 && !isOpen ) throw new HostError( 403 , { code: "unchecked" , message: "Nobody has checked yet who somebody on the list is." , source: "browser" , details: { accounts: unchecked } } );
		const keys = [];
		for ( const { account , group } of members ) {
			const found = account ? known.get( account ) : this.newest( group );
			if ( found?.state === "changed" ) throw Trust.changed( account );
			// Nobody signed one that the host made, so its key can be the host's.
			if ( !found || group && this.isHosts( group ) ) throw this.bad( group );
			const { number , box } = account ? { number: found.newest , box: found.keys.get( found.newest )?.box } : found.secret;
			if ( !box ) continue;
			const member = account ?? group;
			keys.push( { member , number , key: Crypt.base64( Crypt.sealBox( Crypt.fromBase64( box ) , "list.key" , [ id , secret , member ] , value ) ) } );
		}
		return keys;
	}

	// secret gives one that the docs of a list are sealed under. It throws if this account cannot
	// open it.
	secret( id , number ) {
		const { versions , secrets , said } = this.lists.get( id ) ?? {};
		if ( !versions || versions[ 0 ].isHosts ) throw new CannotOpen();
		const newest = versions.at( -1 ).list.secret.number;
		if ( !( number >= 1 && number <= newest ) ) throw new CannotOpen();
		if ( !secrets.has( newest ) ) secrets.set( newest , this.prove( id , newest , this.openNewest( id , said.keys , newest ) ) );
		for ( let at = newest - 1; at >= number; at-- ) {
			if ( secrets.has( at ) ) continue;
			const { key } = said.older.find( ( one ) => one.secret === at ) ?? {};
			if ( !key ) throw new CannotOpen();
			secrets.set( at , this.prove( id , at , Crypt.open( secrets.get( at + 1 ) , "list.older" , [ id , at ] , Crypt.fromBase64( key ) ) ) );
		}
		return secrets.get( number );
	}

	openNewest( id , keys , newest ) {
		for ( const { member , secret , number , key } of keys ) {
			if ( secret !== newest ) continue;
			try {
				const pair = member === this.account ? Keys.boxOf( this.keys.all.get( number ) ) : this.boxOf( member , number );
				return Crypt.openBox( pair , "list.key" , [ id , secret , member ] , Crypt.fromBase64( key ) );
			} catch ( error ) {
				// There may be another way in, through a group.
				console.debug( error );
			}
		}
		throw new CannotOpen();
	}

	// boxOf gives the pair of a group, which secrets of other lists are sealed to.
	boxOf( id , number ) {
		return Crypt.boxPair( Crypt.subkey( this.secret( id , number ) , "list.box" ) );
	}

	// prove checks that a secret is the one that the text of the list names. Anybody can seal one
	// to an account.
	prove( id , number , secret ) {
		const { list } = this.lists.get( id ).versions.find( ( one ) => one.list.secret.number === number );
		if ( Crypt.base64( Crypt.subkey( secret , "list.check" ) ) !== list.secret.check ) throw new CannotOpen();
		return secret;
	}

	// forCollection gives what the keys of a collection's docs are sealed with.
	forCollection( id , number , collection ) {
		return Crypt.subkey( this.secret( id , number ) , "list.collection" , collection );
	}

	// rights gives what an account may do now, or null.
	rights( id , account = this.account , now = Date.now() ) {
		const list = this.newest( id );
		return list && ListText.rights( list , account , now , ( group ) => this.newest( group ) );
	}

	// isHosts says whether the host made a list, for docs that it can read.
	isHosts( id ) {
		return this.lists.get( id )?.versions[ 0 ].isHosts === true;
	}

	// secretBy gives who made the secret that a list has now. They know it for as long as it is the
	// same, also when they are not on the list any more.
	secretBy( id ) {
		const { versions } = this.lists.get( id );
		const { number } = versions.at( -1 ).list.secret;
		return versions.find( ( { list } ) => list.secret.number === number ).by;
	}

	// had gives the most that an account could do in one version of a list. An end date says
	// nothing here, because nobody signs when something was written. Which version a group had then
	// is not signed either, so every one of them counts.
	had( id , number , account ) {
		const { list , isHosts } = this.lists.get( id )?.versions[ number - 1 ] ?? {};
		if ( !list || isHosts ) return null;
		let most = null;
		const groups = list.members.filter( ( { group } ) => group ).map( ( { group } ) => this.lists.get( group )?.versions ?? [] );
		const longest = Math.max( 1 , ...groups.map( ( { length } ) => length ) );
		for ( let at = 0; at < longest; at++ ) {
			const found = ListText.rights( list , account , -Infinity , ( group ) => this.lists.get( group )?.versions[ at ]?.list );
			if ( found && ( !most || ListText.RIGHTS.indexOf( found.can ) > ListText.RIGHTS.indexOf( most.can ) ) ) most = found;
		}
		return most;
	}
}

const Shared = {
	accounts: new Map(),

	// of gives the lists of an account, with the keys that it has now.
	of( account , keys ) {
		if ( !this.accounts.has( account ) ) this.accounts.set( account , new SharedLists( account ) );
		const lists = this.accounts.get( account );
		lists.keys = keys;
		return lists;
	},

	forget() {
		this.accounts.clear();
	},
};
