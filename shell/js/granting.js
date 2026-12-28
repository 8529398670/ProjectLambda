// What this account signs for its API keys and for lambdas that only add, and what it seals for the
// keys. And the check of what other
// accounts signed for theirs. The host keeps all of it, and is not believed about it.
const Granting = {
	// How often this goes on after it signed as many docs as one answer names.
	TRIES: 50,
	// How many sealed keys go along with one request.
	AT_ONCE: 200,

	// The newest list of each account that this tab has seen, as { text , key_number }.
	lists: new Map(),

	// newest gives the newest list of an account from what the host gave of it, or the one that this
	// browser saw before if that is newer. `signerOf` gives a public key of an account by its number.
	async newest( account , given , signerOf ) {
		const seen = this.lists.get( account ) ?? ( Visits.here ? null : await Store.kept( "rights" , account ) );
		const fresh = given && await this.check( account , given , signerOf );
		if ( fresh && ( !seen || this.isAfter( fresh , seen ) ) ) {
			this.lists.set( account , fresh );
			if ( !Visits.here ) Store.keep( "rights" , account , fresh );
			return fresh;
		}
		if ( seen ) this.lists.set( account , seen );
		return seen;
	},

	async check( account , { text , signature , key_number } , signerOf ) {
		const { list } = Right.readList( text );
		const signer = list?.account === account && await signerOf( account , key_number );
		if ( !signer || !await Crypt.check( signer , "account.rights" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		return { text , key_number };
	},

	// isAfter says whether a list is newer than another. A device that was removed has only older keys.
	isAfter( one , other ) {
		if ( one.key_number !== other.key_number ) return one.key_number > other.key_number && this.numberOf( one ) > this.numberOf( other );
		return this.numberOf( one ) > this.numberOf( other );
	},

	numberOf( { text } ) {
		return JSON.parse( text ).number;
	},

	// read checks what an account signed for one API key. `isNow` says whether that still counts.
	async read( id , given , lists , signerOf ) {
		if ( !given ) return null;
		const { right } = Right.read( given.text );
		const signer = right?.id === id && await signerOf( right.account , given.key_number );
		if ( !signer || !await Crypt.check( signer , "account.right" , [ given.text ] , Crypt.fromBase64( given.signature ) ) ) return null;
		const newest = await this.newest( right.account , lists[ right.account ] , signerOf );
		const { rights } = newest ? JSON.parse( newest.text ) : { rights: {} };
		return { right , isNow: rights[ id ] === Crypt.hashText( given.text ) };
	},

	// Making them.

	// open gives what is needed to sign and seal for the keys of an account, or null in a browser
	// that has only what one app needs.
	async open( page ) {
		if ( page.link || page.past ) return null;
		const context = await Sharing.open( page );
		const keys = await Keys.of( page.me.id );
		if ( [ ...keys.all.values() ].some( ( { own } ) => !own ) ) return null;
		const signerOf = ( account , number ) => account === page.me.id ? keys.all.get( number )?.sign : null;
		return { ...context , page , keys , signerOf };
	},

	// alone lets only one tab sign for an account.
	alone( { me } , work , options = {} ) {
		return navigator.locks.request( `lambda-rights ${me}` , options , ( lock ) => lock && work() );
	},

	// found asks what there is. A host that gives an older list than before gets nothing signed.
	async found( { ask , me , signerOf } ) {
		const found = await ask( "rights.read" , {} );
		const newest = await this.newest( me , found.list , signerOf );
		if ( ( newest?.text ?? null ) !== ( found.list?.text ?? null ) ) throw new HostError( 500 , { code: "bad_doc" , message: "The host gave an older list of keys than before." , source: "host" } );
		const list = newest && JSON.parse( newest.text );
		for ( const { id , text } of found.rights ) if ( list?.rights[ id ] !== Crypt.hashText( text ) ) throw new CannotOpen();
		return { ...found , newest , list };
	},

	// save signs the next list, with these rights besides those that stay, and without `gone`.
	async save( { ask , me , keys } , { newest , list } , rights , gone = [] ) {
		const { signer } = keys.all.get( keys.newest );
		const sign = async ( label , text ) => ( { text , signature: Crypt.base64( await Crypt.sign( signer , label , [ text ] ) ) } );
		const all = new Map( Object.entries( list?.rights ?? {} ).filter( ( [ id ] ) => !gone.includes( id ) ) );
		const signed = [];
		for ( const right of rights ) {
			const { id , account , sign: own , box , lambda , collections } = right;
			const text = JSON.stringify( lambda === undefined ? { id , kind: "key" , account , sign: own , box , collections } : { id , kind: "lambda" , account , sign: own , lambda , collections } );
			signed.push( await sign( "account.right" , text ) );
			all.set( id , Crypt.hashText( text ) );
		}
		const text = JSON.stringify( { account: me , number: ( list?.number ?? 0 ) + 1 , previous: newest ? Crypt.hashText( newest.text ) : null , rights: Object.fromEntries( all ) } );
		await ask( "rights.save" , { key_number: keys.newest , rights: signed , list: [ await sign( "account.rights" , text ) ] } );
	},

	// grant lets a key open end-to-end docs. `opens` says by name what it can read, and change, and
	// `isAll` that this is everything.
	async grant( account , key , opens , isAll ) {
		await this.grantOn( await Page.openAccount( account ) , key , opens , isAll );
	},

	async grantOn( page , key , opens , isAll ) {
		const account = page.me.id;
		const context = await this.open( page );
		if ( !context ) throw Keys.closed();
		const { key_access: access } = Picks.own( page );
		if ( access === "none" ) return;
		const [ , id , text ] = key.split( "." );
		const secret = Crypt.fromBase64( text );
		const box = Crypt.boxPair( Crypt.subkey( secret , "key.box" ) ).publicKey;
		const { publicKey } = await Crypt.signer( Crypt.subkey( secret , "key.sign" ) );
		Crypt.wipe( secret );
		await this.alone( context , async () => {
			await this.sign( context , ( found ) => {
				const named = Object.entries( opens ).filter( ( [ name ] ) => Object.hasOwn( found.collections , name ) );
				const collections = !isAll || access !== "all" ? Object.fromEntries( named.map( ( [ name , writes ] ) => [ found.collections[ name ] , writes ? "change" : "read" ] ) ) : "all";
				return { id , account , sign: Crypt.base64( publicKey ) , box: Crypt.base64( box ) , collections };
			});
			await this.give( context , await this.found( context ) );
		});
	},

	// sign saves the right that `make` gives for what there is.
	async sign( context , make ) {
		for ( let left = Sharing.TRIES; ; left-- ) {
			const found = await this.found( context );
			try {
				await this.save( context , found , [ make( found ) ] );
				return;
			} catch ( error ) {
				// Another browser signed one meanwhile.
				if ( error.code !== "changed" || left === 0 ) throw error;
			}
		}
	},

	// allow lets a lambda add end-to-end docs when it runs with nobody there. `right` is what the
	// host asks for, and `names` are the collections that this person picked. Only a press of theirs
	// leads here.
	async allow( account , right , names ) {
		await this.allowOn( await Page.openAccount( account ) , right , names );
	},

	async allowOn( page , { id , lambda , sign , collections } , names ) {
		const account = page.me.id;
		const context = await this.open( page );
		if ( !context ) throw Keys.closed();
		await this.alone( context , () => this.sign( context , ( found ) => {
			const picked = new Set( names.map( ( name ) => found.collections[ name ] ) );
			if ( collections.length === 0 || !collections.every( ( one ) => picked.has( one ) ) ) throw new HostError( 500 , { code: "bad_right" , message: Text.get( "schedules.bad_right" ) , source: "browser" } );
			return { id , account , sign , lambda , collections: Object.fromEntries( collections.map( ( one ) => [ one , "add" ] ) ) };
		}));
	},

	// allowAsked does that for a schedule or a webhook that needs it, as the host gave it.
	// Where the host can open the docs itself, it gets now what it needs for that, because nobody has
	// to be here when the first one comes.
	async allowAsked( { account , right , collections } ) {
		if ( Object.keys( collections ).length > 0 ) {
			try {
				const page = await Page.openAccount( account );
				await Picks.give( page , await Sharing.open( page ) );
			} catch ( error ) { console.error( error ); }
		}
		if ( !right || right.is_signed ) return;
		await this.allow( account , right , Object.entries( collections ).filter( ( [ , does ] ) => does === "add" ).map( ( [ name ] ) => name ) );
	},

	// give seals what the keys can open and do not have yet.
	async give( context , { rights } ) {
		const given = [];
		for ( const one of rights ) {
			const { right } = Right.read( one.text );
			for ( const wanted of one.wanted ) {
				try { given.push( ...await this.sealed( context , right , wanted ) ); } catch ( error ) { console.error( error ); }
			}
		}
		for ( let at = 0; at < given.length; at += this.AT_ONCE ) await context.ask( "rights.save" , { key_number: context.keys.newest , subkeys: given.slice( at , at + this.AT_ONCE ) } );
	},

	async sealed( { me , ask , lists , keys } , right , { account , list , number , collections , docs } ) {
		const own = account && keys.all.get( number );
		if ( account && ( account !== me || !own ) ) return [];
		if ( list ) {
			// The number is that of the secret. One that is newer than what is here comes with a new list.
			await lists.load( ask , [ { id: list , number: 0 } ] , ( lists.newest( list )?.secret.number ?? 0 ) < number );
			if ( !lists.newest( list ) || lists.isHosts( list ) ) return [];
		}
		const keyOf = ( collection ) => list ? lists.forCollection( list , number , collection ) : Keys.forCollection( own , collection );
		const seal = ( item , raw ) => ( { key: right.id , whose: list ?? account , number , item , sealed: Crypt.base64( Crypt.sealBox( Crypt.fromBase64( right.box ) , "key.subkeys" , [ right.id , list ?? account , number , item ] , raw ) ) } );
		const may = ( collection ) => Right.may( right , collection ) !== null;
		const all = collections.filter( may ).map( ( collection ) => seal( collection , keyOf( collection ) ) );
		// The keys of what a lambda made are sealed for the account.
		for ( const { collection , uuid , key } of own ? docs : [] ) {
			if ( may( collection ) ) all.push( seal( uuid , Crypt.openBox( Keys.boxOf( own ) , "doc.key.account" , [ collection , uuid , number ] , Crypt.fromBase64( key ) ) ) );
		}
		return all;
	},

	// stopped takes a key off the list at once that was stopped.
	async stopped( accounts ) {
		for ( const account of accounts ) {
			try { await this.keepUp( await Page.openAccount( account ) , {} ); } catch ( error ) {
				// The next page that this person opens does it.
				console.error( error );
			}
		}
	},

	// keepUp does for the keys of an account what is due: it seals what is new for them, signs again
	// what a key changed last that was stopped, and then takes that one off the list.
	async keepUp( page , options = { ifAvailable: true } ) {
		const context = await this.open( page );
		if ( !context ) return;
		await this.alone( context , async () => {
			for ( let left = this.TRIES; left > 0 && Page.isOpen( page ); left-- ) {
				const found = await this.found( context );
				if ( !found.list ) return;
				await this.give( context , found );
				if ( await this.signAgain( page , found.docs ) ) continue;
				await this.tidy( context , found );
				return;
			}
		} , options );
	},

	// tidy signs the next list if something in it does not count any more.
	async tidy( context , found ) {
		const gone = found.ended.filter( ( { is_used: isUsed } ) => !isUsed ).map( ( { id } ) => id );
		const isAll = Picks.own( context.page ).key_access === "all";
		// Those for everything get what is there now, once the owner picked something else.
		const wide = isAll ? [] : found.rights.map( ( { text } ) => Right.read( text ).right ).filter( ( { collections } ) => collections === "all" );
		if ( gone.length === 0 && wide.length === 0 && found.newest.key_number === context.keys.newest ) return;
		const all = Object.fromEntries( Object.values( found.collections ).map( ( id ) => [ id , "change" ] ) );
		await this.save( context , found , wide.map( ( right ) => ( { ...right , collections: all } ) ) , gone );
	},

	// signAgain saves docs as they are, so that this account has signed them itself. It says whether
	// it did that with any.
	async signAgain( page , docs ) {
		let count = 0;
		for ( const [ name , some ] of Map.groupBy( docs , ( { collection } ) => collection ) ) {
			const collection = page.collections.find( ( one ) => one.name === name );
			if ( collection?.access !== "write" ) continue;
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			for ( const { id , uuid } of some ) {
				const doc = copy.docs.get( uuid );
				if ( !doc?.item.sealed?.right || !copy.isThere( doc ) || copy.isBroken( doc ) ) continue;
				if ( doc.item.list && ( copy.lists.rights( doc.item.list.id )?.can ?? "read" ) === "read" ) continue;
				const change = { verb: "docs.set" , input: { fields: {} } , collection , isNew: false , id , base: null , create: false };
				const done = await Docs.write( page , [ change ] , { action_id: Transport.newId() } ).catch( ( error ) => { console.error( error ); return null; } );
				if ( done ) count++;
			}
		}
		return count > 0;
	},

	forget() {
		this.lists.clear();
	},
};
