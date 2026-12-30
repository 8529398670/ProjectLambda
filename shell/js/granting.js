// What this account signs for its API keys and for lambdas that only add, and what it seals for the
// keys. And the check of what other
// accounts signed for theirs. The host keeps all of it, and is not believed about it.
const Granting = {
	// How often this goes on after it signed as many docs as one answer names.
	TRIES: 50,
	// How many sealed keys go along with one request.
	AT_ONCE: 200,

	// How long this tab goes by what it knows before it looks what other tabs learned, in milliseconds.
	LOOKS_AFTER: 1000,

	// The newest list of each account that this tab has seen, as { text , key_number }.
	lists: new Map(),
	// When this tab looked last what the browser has kept, and what it found.
	looks: new Map(),

	// newest gives the newest list of an account from what the host gave of it, or the one that this
	// browser saw before if that is newer. `signerOf` gives a public key of an account by its number.
	async newest( account , given , signerOf ) {
		const kept = await this.kept( account );
		const fresh = given && await this.check( account , given , signerOf );
		// Much can have happened while this waited, such as a key that was stopped. So it compares with
		// what is known now, and waits for nothing between that and noting it.
		const known = this.lists.get( account );
		const best = [ known , kept , fresh ].filter( Boolean ).reduce( ( best , one ) => best && !this.isAfter( one , best ) ? best : one , null );
		if ( best && best !== known ) {
			this.lists.set( account , best );
			if ( best === fresh ) this.keep( account , fresh );
		}
		return best;
	},

	// kept gives the list that this browser has kept, which another tab can have done.
	kept( account ) {
		if ( Visits.here ) return null;
		const last = this.looks.get( account );
		if ( last && Date.now() - last.at < this.LOOKS_AFTER ) return last.found;
		const found = Store.kept( "rights" , account );
		this.looks.set( account , { at: Date.now() , found } );
		return found;
	},

	// keep never puts an older one in the place of what another tab kept.
	async keep( account , list ) {
		if ( Visits.here ) return;
		await navigator.locks.request( `lambda-lists ${account}` , async () => {
			const kept = await Store.kept( "rights" , account );
			if ( !kept || this.isAfter( list , kept ) ) await Store.keep( "rights" , account , list );
		});
	},

	async check( account , { text , signature , key_number } , signerOf ) {
		const { list } = Right.readList( text );
		const signer = list?.account === account && await signerOf( account , key_number );
		if ( !signer || !await Crypt.check( signer , "account.rights" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		return { text , key_number };
	},

	// isAfter says whether a list is newer than another. A device that was removed has only older keys.
	isAfter( one , other ) {
		if ( one.key_number !== other.key_number ) return one.key_number > other.key_number;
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
		// The host could have kept from another browser of the same person that it was stopped.
		const off = await Firsts.of( "off" , right.account ) ?? [];
		return { right , isNow: rights[ id ] === Crypt.hashText( given.text ) && !off.includes( id ) , number: newest?.key_number ?? 0 };
	},

	// Making them.

	// open gives what is needed to sign and seal for the keys of an account, or null in a browser
	// that has only what one app needs.
	async open( page ) {
		if ( page.link || page.past ) return null;
		const context = await Sharing.open( page );
		const keys = await Keys.of( page.me.id );
		if ( [ ...keys.all.values() ].some( ( { own } ) => !own ) ) return null;
		return { ...context , page , keys , signerOf: this.ownSigner( page.me.id , keys ) };
	},

	ownSigner( me , keys ) {
		return ( account , number ) => account === me ? keys.all.get( number )?.sign : null;
	},

	// isProven says whether a list is from a device that still belongs to this account. One that was removed
	// has the older keys, so with those only a list counts that the browser which made the newest key saw
	// before that, or that the person said yes to.
	async isProven( me , { text , key_number: number } , keys ) {
		if ( number === keys.newest ) return true;
		const kept = await Firsts.of( "renewed" , me );
		return kept?.text === text && kept.number === keys.newest;
	},

	// before gives the lists that count now, by account, for a browser that is about to make new keys. It
	// runs while the keys of the owner are still opening, so it can use nothing that waits for those.
	async before( accounts ) {
		const lists = new Map();
		await Promise.all( [ ...accounts ].map( async ( [ me , keys ] ) => {
			try {
				const { list } = await Docs.ask( await Page.openBare( me ) , "rights.read" , {} );
				if ( list && await this.isProven( me , list , keys ) && ( await this.newest( me , list , this.ownSigner( me , keys ) ) )?.text === list.text ) lists.set( me , list.text );
			} catch ( error ) { console.error( error ); }
		}));
		return lists;
	},

	// renewed signs them again with the newest key. If that does not work now, a later page of this browser
	// does it, and until then the API keys get nothing that is sealed with the new one.
	async renewed( lists , number ) {
		for ( const [ me , text ] of lists ) await Firsts.keep( "renewed" , me , { text , number } );
		Promise.all( [ ...lists.keys() ].map( async ( me ) => this.keepUp( await Page.openAccount( me ) , {} ) ) ).catch( ( error ) => console.error( error ) );
	},

	// look says what is on the signed list of an account besides the API keys that the host names, and
	// whether the list is proven, or missing. There is nothing if all is right.
	async look( account , shown ) {
		const page = await Page.openAccount( account );
		const context = await this.open( page );
		if ( !context ) return null;
		for ( let isAgain = false; ; isAgain = true ) {
			const { list , rights } = await context.ask( "rights.read" , {} );
			const seen = await this.newest( account , null , context.signerOf );
			if ( !list && !seen ) return null;
			// It is not signed, or older than what this browser saw, or gone.
			if ( !list || !await this.check( account , list , context.signerOf ) || seen && this.isAfter( seen , list ) ) return { account , isMissing: true , ids: [] };
			const named = JSON.parse( list.text ).rights;
			const all = Object.keys( named );
			// What a right is for counts only if it is the one that was signed.
			const kinds = new Map( rights.filter( ( { id , text } ) => named[ id ] === Crypt.hashText( text ) ).map( ( { text } ) => Right.read( text ).right ).filter( Boolean ).map( ( right ) => [ right.id , right ] ) );
			if ( !await this.isProven( account , list , context.keys ) ) return { account , isProven: false , text: list.text , ids: all , lambdas: new Map( [ ...kinds ].map( ( [ id , { lambda } ] ) => [ id , lambda ] ) ) };
			const ids = all.filter( ( id ) => !shown.has( id ) && kinds.get( id )?.kind !== "lambda" );
			if ( ids.length === 0 ) return null;
			if ( isAgain ) return { account , isProven: true , ids };
			// Those that ended by themselves go now.
			await this.keepUp( page , {} );
		}
	},

	// vouch takes a list that nobody else can prove, because the person said so. What is in `gone` goes.
	async vouch( { account , text , ids } , isMine ) {
		const page = await Page.openAccount( account );
		const context = await this.open( page );
		if ( !context ) throw Keys.closed();
		if ( !isMine ) for ( const id of ids ) await Firsts.stop( account , id );
		await Firsts.keep( "renewed" , account , { text , number: context.keys.newest } );
		await this.keepUp( page , {} );
	},

	// alone lets only one tab sign for an account.
	alone( { me } , work , options = {} ) {
		return navigator.locks.request( `lambda-rights ${me}` , options , ( lock ) => lock && work() );
	},

	// found asks what there is. A host that gives an older list than before gets nothing signed.
	async found( { ask , me , keys , signerOf } ) {
		const found = await ask( "rights.read" , {} );
		if ( found.list && !await this.isProven( me , found.list , keys ) ) throw new HostError( 409 , { code: "unproven" , message: Text.get( "api_keys.unproven_first" ) , source: "browser" } );
		const newest = await this.newest( me , found.list , signerOf );
		if ( ( newest?.text ?? null ) !== ( found.list?.text ?? null ) ) throw new HostError( 500 , { code: "bad_doc" , message: "The host gave an older list of keys than before." , source: "host" } );
		const list = newest && JSON.parse( newest.text );
		for ( const { id , text } of found.rights ) if ( list?.rights[ id ] !== Crypt.hashText( text ) ) throw new CannotOpen();
		return { ...found , newest , list };
	},

	// save signs the next list, with these rights besides those that stay, and without `gone`. It gives
	// what there is then.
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
		// This browser takes no older one from now on, whatever the host says next.
		const saved = { text , key_number: keys.newest };
		this.lists.set( me , saved );
		await this.keep( me , saved );
		return { newest: saved , list: JSON.parse( text ) };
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
			await this.sign( context , async ( found ) => {
				await Firsts.sure( page.instance.id , found.collections , Object.keys( opens ) );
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
				await this.save( context , found , [ await make( found ) ] );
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
		await this.alone( context , () => this.sign( context , async ( found ) => {
			await Firsts.sure( page.instance.id , found.collections , names );
			const picked = new Set( names.map( ( name ) => found.collections[ name ] ) );
			if ( collections.length === 0 || !collections.every( ( one ) => picked.has( one ) ) ) throw new HostError( 500 , { code: "bad_right" , message: Text.get( "schedules.bad_right" ) , source: "browser" } );
			return { id , account , sign , lambda , collections: Object.fromEntries( collections.map( ( one ) => [ one , "add" ] ) ) };
		}));
	},

	// allowAsked does that for a schedule or a webhook that needs it, as the host gave it. `picked` is
	// what the person picked in the form, and the host gets nothing beyond that.
	// Where the host can open the docs itself, it gets now what it needs for that, because nobody has
	// to be here when the first one comes.
	async allowAsked( { right } , { account , collections } ) {
		if ( Object.keys( collections ).length > 0 ) {
			try {
				const page = await Page.openAccount( account );
				await Picks.give( page , await Sharing.open( page ) );
			} catch ( error ) { console.error( error ); }
		}
		if ( !right || right.is_signed ) return;
		await this.allow( account , right , Object.entries( collections ).filter( ( [ , does ] ) => does === "add" ).map( ( [ name ] ) => name ) );
	},

	// askAllowed does it for one that is there already, and says first what it lets it do.
	async askAllowed( one ) {
		const names = Object.entries( one.collections ).filter( ( [ , does ] ) => does === "add" ).map( ( [ name ] ) => name );
		const isYes = await Ask.show( Text.get( "schedules.allow_heading" ) , Text.get( "schedules.allow_body" , { lambda: one.lambda , collections: names.join( ", " ) } ) , Text.get( "schedules.allow" ) , Text.get( "ask.no" ) );
		if ( isYes ) await this.allowAsked( one , one );
	},

	// give seals what the keys can open and do not have yet. One that was stopped here gets nothing,
	// also if the host says that it goes on.
	async give( context , { rights } ) {
		if ( Picks.own( context.page ).key_access === "none" ) return;
		const [ given , stopped ] = [ [] , await Firsts.stopped( context.me ) ];
		for ( const one of rights ) {
			const { right } = Right.read( one.text );
			if ( stopped.has( right.id ) ) continue;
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
			if ( !lists.newest( list ) || lists.isHosts( list ) || !lists.isProven( list ) ) return [];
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

	// stopped takes a right off the lists at once that was stopped. It says whether none of them has it
	// any more, as far as this browser knows. With `isSigned` it has to have been on one.
	async stopped( accounts , id , isSigned = false ) {
		for ( const account of accounts ) await Firsts.stop( account , id );
		let [ isOut , wasThere ] = [ true , !isSigned ];
		for ( const account of accounts ) {
			try {
				const page = await Page.openAccount( account );
				if ( !wasThere ) {
					const { list } = await Docs.ask( page , "rights.read" , {} );
					wasThere = Boolean( list ) && Object.hasOwn( Right.readList( list.text ).list?.rights ?? {} , id );
				}
				await this.keepUp( page , {} );
				const list = this.lists.get( account );
				if ( list && Object.hasOwn( JSON.parse( list.text ).rights , id ) ) isOut = false;
			} catch ( error ) {
				// The next page that this person opens tries it again.
				console.error( error );
				isOut = false;
			}
		}
		return isOut && wasThere;
	},

	// tellStopped does it, and tells the person if it did not work.
	async tellStopped( accounts , id , said , isSigned = false ) {
		const isOut = await this.stopped( accounts , id , isSigned );
		if ( said || !isOut ) Manage.tell( Text.get( isOut ? said : "api_keys.not_signed" ) );
	},

	// keepUp does for the keys of an account what is due: it seals what is new for them, signs again
	// what a key changed last that was stopped, and then takes that one off the list.
	async keepUp( page , options = { ifAvailable: true } ) {
		const context = await this.open( page );
		if ( !context ) return;
		await this.alone( context , async () => {
			// The page of an app has only its own collections.
			let whole = null;
			for ( let left = this.TRIES; left > 0 && Page.isOpen( page ); left-- ) {
				const found = await this.found( context ).catch( ( error ) => {
					// The screen for keys asks about that one.
					if ( error.code === "unproven" ) return {};
					throw error;
				});
				if ( !found.list ) return;
				await this.give( context , found );
				const over = await this.over( context , found );
				if ( over.size > 0 || found.docs.length > 0 || found.deletions.length > 0 ) {
					whole ??= await Page.openAccount( context.me );
					if ( await this.signAgain( whole , [ ...found.docs , ...await this.changedBy( whole , over ) ] ) ) continue;
					if ( await this.confirm( whole , context , found.deletions ) ) continue;
				}
				await this.tidy( context , found );
				return;
			}
		} , options );
	},

	// over gives what is on the list and must not be, by what this browser knows itself: what was
	// stopped here, and every key once the owner picked that they open nothing. The host could leave one out
	// of what it gives, so everything counts as a key that is not shown to be of a lambda.
	async over( { me , page } , { list , rights } ) {
		const stopped = await Firsts.stopped( me );
		const isNone = Picks.own( page ).key_access === "none";
		const lambdas = new Set( rights.map( ( { text } ) => Right.read( text ).right ).filter( ( right ) => right?.kind === "lambda" ).map( ( { id } ) => id ) );
		return new Set( Object.keys( list.rights ).filter( ( id ) => stopped.has( id ) || isNone && !lambdas.has( id ) ) );
	},

	// changedBy finds the docs in this browser that one of these changed last, whatever the host says.
	async changedBy( page , ids ) {
		const docs = [];
		if ( ids.size === 0 ) return docs;
		for ( const collection of page.collections.filter( ( { access } ) => access === "write" ) ) {
			await Docs.sync( page , collection );
			for ( const doc of Docs.copy( page , collection ).docs.values() ) if ( ids.has( doc.item.sealed?.right ) ) docs.push( { collection: collection.name , id: doc.item.id , uuid: doc.item.uuid } );
		}
		return docs;
	},

	// confirm signs that a key could still delete what it did, before it goes off the list. A browser that
	// comes later would not take that from a key that was stopped. It says whether it did that with any.
	async confirm( page , context , deletions ) {
		const { signer } = context.keys.all.get( context.keys.newest );
		const signed = [];
		for ( const [ name , some ] of Map.groupBy( deletions , ( { collection } ) => collection ) ) {
			const collection = page.collections.find( ( one ) => one.name === name );
			if ( !collection ) continue;
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			for ( const { uuid } of some ) {
				const item = copy.docs.get( uuid )?.item;
				if ( !item?.deleted || item.is_unsure || !item.sealed?.right || copy.signedBy( item ) !== context.me ) continue;
				signed.push( { collection: name , uuid , revision: item.revision , signature: Crypt.base64( await Crypt.sign( signer , ...copy.statement( item ) ) ) } );
			}
		}
		if ( signed.length > 0 ) await Docs.ask( page , "rights.save" , { key_number: context.keys.newest , deletions: signed } );
		return signed.length > 0;
	},

	// tidy signs the next list if something in it does not count any more.
	async tidy( context , found ) {
		const gone = found.ended.filter( ( { is_used: isUsed } ) => !isUsed ).map( ( { id } ) => id );
		const isAll = Picks.own( context.page ).key_access === "all";
		// Those for everything get what is there now, once the owner picked something else.
		const wide = isAll ? [] : found.rights.map( ( { text } ) => Right.read( text ).right ).filter( ( { collections } ) => collections === "all" );
		const over = [ ...await this.over( context , found ) ].filter( ( id ) => !gone.includes( id ) );
		const isFine = gone.length === 0 && wide.length === 0 && found.newest.key_number === context.keys.newest;
		const all = Object.fromEntries( Object.values( found.collections ).map( ( id ) => [ id , "change" ] ) );
		const now = isFine ? found : await this.save( context , found , wide.map( ( right ) => ( { ...right , collections: all } ) ) , gone );
		// The host does not say of these that they ended, or still needs one for a doc.
		if ( over.length > 0 ) await this.save( context , now , [] , over );
		const taken = [ ...gone , ...over ];
		if ( taken.length > 0 ) await Firsts.keep( "off" , context.me , [ ...new Set( [ ...await Firsts.of( "off" , context.me ) ?? [] , ...taken ] ) ] );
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
		this.looks.clear();
	},
};
