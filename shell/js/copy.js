// The docs of one collection as this tab knows them, and the checks that the host is
// honest about them. What it gives has to be signed, has to be what was asked for, and
// is never older than what was seen before.
class Copy {
	// Goes up with everything that is asked and learned, to tell which came first.
	static clock = 0;

	constructor( id , instance , account ) {
		// `docs` has { item , change , at , data } by UUID. An item is what the host gave.
		Object.assign( this , { id , instance , account , docs: new Map() , ids: new Map() , keys: null } );
		// Up to which change this tab has everything, and the number of the newest signed
		// mode that was seen.
		Object.assign( this , { position: 0 , modeNumber: 0 , startsOver: false } );
		// Whether a doc was seen that the host cannot open.
		this.hasSealed = false;
		this.loading = null;
		this.running = Promise.resolve();
		this.waiting = null;
		this.saving = Promise.resolve();
	}

	// load takes what the browser kept. That was checked before it was kept.
	load() {
		this.loading ??= Store.read( this.id ).then( ( kept ) => {
			if ( !kept ) return;
			this.position = kept.head.position;
			this.modeNumber = Math.max( this.modeNumber , kept.head.mode_number );
			for ( const { item , change } of kept.docs ) this.put( item , change );
		} );
		return this.loading;
	}

	// open gets all that is needed to open docs.
	async open( fresh = false ) {
		await this.load();
		this.keys = await Keys.of( this.account , fresh );
	}

	find( id ) {
		const doc = this.docs.get( this.ids.get( id ) );
		return doc && !doc.item.deleted ? doc : null;
	}

	bad( id ) {
		return new HostError( 500 , { code: "bad_doc" , message: "The host gave a doc that is not right." , source: "host" , details: { id: String( id ) } } );
	}

	put( item , change = 0 ) {
		const doc = { item , change , at: ++Copy.clock , data: undefined };
		this.docs.set( item.uuid , doc );
		this.ids.set( item.id , item.uuid );
		if ( item.sealed ) this.hasSealed = true;
		return doc;
	}

	// take checks items that were asked for at a time and keeps them. `takesPlain` says
	// whether docs that the host can read belong here. `permits` are those of the lambdas
	// that changed some of them.
	async take( { items , permits = {} } , asked , takesPlain ) {
		const checked = new Map();
		const permitOf = ( id ) => {
			if ( !checked.has( id ) ) checked.set( id , this.readPermit( id , permits[ id ] ) );
			return checked.get( id );
		};
		await Promise.all( items.map( async ( item ) => {
			if ( this.isSame( item ) ) return;
			const isRight = item.sealed ? await this.isSigned( item , permitOf ) : takesPlain && "data" in item || takesPlain && item.deleted === true;
			if ( !isRight ) throw this.bad( item.id );
		} ) );
		for ( const { change = 0 , ...item } of items ) {
			const [ known , uuid ] = [ this.docs.get( item.uuid ) , this.ids.get( item.id ) ];
			if ( this.isSame( item ) ) {
				known.change = Math.max( known.change , change );
				continue;
			}
			if ( uuid && uuid !== item.uuid || known && known.item.id !== item.id ) throw this.bad( item.id );
			if ( known?.item.sealed && !item.sealed ) throw this.bad( item.id );
			if ( known && item.revision <= known.item.revision ) {
				// What this tab learned while the host was answering can be newer.
				if ( item.revision < known.item.revision && known.at > asked ) continue;
				if ( item.revision < known.item.revision || item.sealed ) throw this.bad( item.id );
			}
			this.put( item , change );
		}
	}

	isSame( { uuid , id , revision , deleted , sealed } ) {
		const known = this.docs.get( uuid )?.item;
		const same = known?.sealed && sealed && known.id === id && known.revision === revision && !known.deleted === !deleted;
		return Boolean( same ) && [ "action" , "key" , "key_number" , "body" , "signature" , "permit" ].every( ( name ) => known.sealed[ name ] === sealed[ name ] );
	}

	// fields are what a doc's signature is about.
	fields( { id , uuid , revision , deleted = false } , { action , key_number } , key , body ) {
		return [ this.instance , this.id , uuid , this.account , revision , deleted , action , key_number , key , body , id ];
	}

	// keyNumbered gives one key of the account, and asks for newer ones if it has to.
	async keyNumbered( number ) {
		if ( !this.keys.all.has( number ) ) this.keys = await Keys.of( this.account , true );
		return this.keys.all.get( number );
	}

	// readPermit gives what the account let a lambda do in one call. It is null if the
	// account did not sign that.
	async readPermit( id , { text , signature , key_number } ) {
		const key = await this.keyNumbered( key_number );
		if ( !key || Crypt.shortHash( text ) !== id ) return null;
		if ( !await Crypt.check( key.sign , "lambda.permit" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		const permit = JSON.parse( text );
		if ( permit.instance !== this.instance || permit.account !== this.account ) return null;
		const { change = [] , create = false } = permit.collections[ this.id ] ?? {};
		return { action: permit.action , sign: Crypt.fromBase64( permit.sign ) , change: new Set( change ) , create };
	}

	// signerOf gives the public key that has to have signed a doc's last change: the
	// account's, or that of a lambda which was allowed to make it.
	async signerOf( { id , uuid , sealed } , key , permitOf ) {
		if ( !sealed.permit ) return key.sign;
		const permit = await permitOf( sealed.permit );
		if ( !permit || permit.action !== sealed.action ) return null;
		const isAllowed = permit.change.has( uuid ) || permit.create && Crypt.madeDoc( permit.action , this.id , id ) === uuid;
		return isAllowed ? permit.sign : null;
	}

	async isSigned( item , permitOf ) {
		try {
			const { sealed } = item;
			const key = await this.keyNumbered( sealed.key_number );
			if ( !key || item.owner !== this.account ) return false;
			const signer = await this.signerOf( item , key , permitOf );
			if ( !signer ) return false;
			const [ wrapped , body , signature ] = [ sealed.key , sealed.body , sealed.signature ].map( ( text ) => Crypt.fromBase64( text ) );
			return await Crypt.check( signer , "doc.change" , this.fields( item , sealed , wrapped , body ) , signature );
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			return false;
		}
	}

	// dataOf opens a doc, once.
	dataOf( doc ) {
		if ( doc.data === undefined ) doc.data = this.read( doc.item );
		return doc.data;
	}

	read( item ) {
		// The host gives what it can read as text, or it would lose digits on the way.
		if ( !item.sealed ) return typeof item.data === "string" ? Fields.read( item.data ) : item.data;
		try {
			const body = Crypt.open( this.keyOf( item ) , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) );
			return Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( body ) );
		} catch ( error ) {
			console.error( error );
			throw this.bad( item.id );
		}
	}

	keyOf( { uuid , sealed } ) {
		const key = this.keys.all.get( sealed.key_number );
		const [ fields , wrapped ] = [ [ this.id , uuid , sealed.key_number ] , Crypt.fromBase64( sealed.key ) ];
		// Only a lambda seals a key to the public half.
		if ( wrapped[ 0 ] === Crypt.HYBRID ) return Crypt.openBox( Keys.boxOf( key ) , "doc.key.account" , fields , wrapped );
		return Crypt.open( Keys.forCollection( key , this.id ) , "doc.key.account" , fields , wrapped );
	}

	// seal makes the next state of a doc, or a new one with that ID. It gives the item as
	// the host will have it.
	async seal( before , id , data , deleted , action ) {
		const { newest , all } = this.keys;
		const [ uuid , revision ] = before ? [ before.uuid , before.revision + 1 ] : [ Transport.newId() , 1 ];
		// Whoever had an older key of the account may know the doc's key too, and so does the
		// host if a lambda changed the doc.
		const keeps = before?.sealed.key_number === newest && !before.sealed.permit;
		const key = keeps ? this.keyOf( before ) : Crypt.random( 32 );
		const wrapped = keeps ? Crypt.fromBase64( before.sealed.key ) : Crypt.seal( Keys.forCollection( all.get( newest ) , this.id ) , "doc.key.account" , [ this.id , uuid , newest ] , key );
		const body = Crypt.seal( key , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
		Crypt.wipe( key );
		const item = { id: id ?? uuid , uuid , revision , deleted };
		const sealed = { action , key: Crypt.base64( wrapped ) , key_number: newest , body: Crypt.base64( body ) };
		sealed.signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "doc.change" , this.fields( item , sealed , wrapped , body ) ) );
		return { ...item , mode: "end-to-end" , owner: this.account , sealed };
	}

	// sync gets everything that changed. Whoever asks while it runs waits for the next
	// round, because this one may have missed the change they know of.
	sync( ask , takesPlain ) {
		if ( !this.waiting ) {
			const before = this.running.catch( () => {} );
			this.waiting = before.then( () => {
				this.waiting = null;
				this.running = this.catchUp( ask , takesPlain );
				return this.running;
			} );
		}
		return this.waiting;
	}

	async catchUp( ask , takesPlain ) {
		await this.open();
		let part;
		do {
			const asked = ++Copy.clock;
			part = await ask( "docs.changes" , { after: this.position } );
			if ( part.newest < this.position ) {
				// It is not the same history any more. What was seen still counts.
				Object.assign( this , { position: 0 , startsOver: true } );
				part = { more: true };
				continue;
			}
			if ( part.more && part.last <= this.position ) throw this.bad( "" );
			await this.take( part , asked , takesPlain );
			this.position = part.last;
		} while ( part.more );
		this.save();
	}

	// save keeps the copy in the browser. Nobody waits for it.
	save() {
		this.saving = this.saving.then( async () => {
			const head = { position: this.position , mode_number: this.modeNumber };
			const docs = [ ...this.docs.values() ].filter( ( { change } ) => change > 0 ).map( ( { item , change } ) => ( { item , change } ) );
			const all = this.startsOver;
			this.startsOver = false;
			await Store.write( this.id , head , docs , all );
		} );
	}
}
