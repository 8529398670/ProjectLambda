// The docs of one collection as this tab knows them, and the checks that the host is
// honest about them. What it gives has to be signed, has to be what was asked for, and
// is never older than what was seen before.
class Copy {
	// Goes up with everything that is asked and learned, to tell which came first.
	static clock = 0;

	constructor( id , instance , account ) {
		// `docs` has { item , at , data , isKept } by UUID. An item is what the host gave.
		Object.assign( this , { id , instance , account , docs: new Map() , ids: new Map() , keys: null } );
		// Up to which change this tab has everything, and the number of the newest signed
		// mode that was seen.
		Object.assign( this , { position: 0 , modeNumber: 0 , isBack: false } );
		// The number of the newest mode that was signed with what was the newest key then.
		this.modeSure = 0;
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
			this.modeSure = Math.max( this.modeSure , kept.head.mode_sure ?? 0 );
			for ( const item of kept.docs ) {
				// Another request may have been faster.
				if ( !( this.docs.get( item.uuid )?.item.revision >= item.revision ) ) this.put( item ).isKept = true;
			}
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

	put( item ) {
		// Who can read it shows in the doc itself, whatever the host says.
		const mode = item.sealed ? "end-to-end" : "host-readable";
		const doc = { item: { ...item , mode } , at: ++Copy.clock , data: undefined , isKept: false };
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
			if ( this.isSame( item ) || this.isLate( item , asked ) ) return;
			const isRight = item.sealed ? await this.isSigned( item , permitOf ) : takesPlain && "data" in item || takesPlain && item.deleted === true;
			if ( !isRight && !this.isLate( item , asked ) ) throw this.bad( item.id );
		} ) );
		const allowed = new Map();
		for ( const { uuid , sealed } of items ) if ( sealed?.permit ) allowed.set( uuid , ( await permitOf( sealed.permit ) )?.change.get( uuid )?.[ 0 ] ?? 0 );
		for ( const { change , ...item } of items ) {
			const [ known , uuid ] = [ this.docs.get( item.uuid ) , this.ids.get( item.id ) ];
			if ( this.isSame( item ) || this.isLate( item , asked ) ) continue;
			if ( uuid && uuid !== item.uuid || known && known.item.id !== item.id ) throw this.bad( item.id );
			if ( known?.item.sealed && !item.sealed ) throw this.bad( item.id );
			// Nobody writes with an older key again, except a device that was removed.
			if ( known?.item.sealed && item.revision > known.item.revision && item.sealed.key_number < known.item.sealed.key_number ) throw this.bad( item.id );
			// This tab can have changed the doc during the check.
			if ( item.sealed?.permit && this.isPassed( item , allowed.get( item.uuid ) ) ) throw this.bad( item.id );
			if ( known && ( item.revision < known.item.revision || item.revision === known.item.revision && item.sealed && !this.hasNewFiles( item ) ) ) throw this.bad( item.id );
			this.put( item );
		}
	}

	// isLate says whether this tab learned of something newer while the host was answering.
	isLate( { uuid , id , revision , sealed } , asked ) {
		const known = this.docs.get( uuid );
		if ( known?.item.id !== id || known.at <= asked ) return false;
		return revision < known.item.revision || revision === known.item.revision && Boolean( known.item.sealed?.new_files ) && !sealed?.new_files;
	}

	isSame( item ) {
		return this.isSameDoc( item ) && Boolean( this.docs.get( item.uuid ).item.sealed.new_files ) === Boolean( item.sealed.new_files );
	}

	// hasNewFiles says whether all that is new is that files were attached with the key that the
	// doc has. That is not signed, because it only decides whether their key is kept.
	hasNewFiles( item ) {
		return this.isSameDoc( item ) && !this.docs.get( item.uuid ).item.sealed.new_files && item.sealed.new_files === true;
	}

	isSameDoc( { uuid , id , revision , deleted , sealed } ) {
		const known = this.docs.get( uuid )?.item;
		const same = known?.sealed && sealed && known.id === id && known.revision === revision && !known.deleted === !deleted;
		return Boolean( same ) && [ "action" , "key" , "key_number" , "body" , "files_keys" , "signature" , "permit" ].every( ( name ) => known.sealed[ name ] === sealed[ name ] );
	}

	// fields are what a doc's signature is about.
	fields( { id , uuid , revision , deleted = false } , { action , key_number , files_keys = "" } , key , body ) {
		return [ this.instance , this.id , uuid , this.account , revision , deleted , action , key_number , key , body , Crypt.fromBase64( files_keys ) , id ];
	}

	// keyNumbered gives one key of the account, and asks for newer ones if it has to.
	async keyNumbered( number ) {
		if ( !this.keys.all.has( number ) ) {
			// Many docs can need the same new key at once.
			this.renewing ??= Keys.of( this.account , true ).finally( () => { this.renewing = null; } );
			this.keys = await this.renewing;
		}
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
		const { change = {} , create = false } = permit.collections[ this.id ] ?? {};
		return { action: permit.action , key_number , sign: Crypt.fromBase64( permit.sign ) , change: new Map( Object.entries( change ) ) , create };
	}

	// signerOf gives the public key that has to have signed a doc's last change: the
	// account's, or that of a lambda which was allowed to make it.
	async signerOf( { id , uuid , sealed } , key , permitOf ) {
		if ( !sealed.permit ) return key.sign;
		const permit = await permitOf( sealed.permit );
		// A lambda gets keys as new as the permit at most. With an older permit, it is from a
		// device that was removed.
		if ( !permit || permit.action !== sealed.action || permit.key_number < sealed.key_number ) return null;
		// A lambda leaves the key of a doc as it is, and does not get to know another one. So
		// nobody who was not there during the call can use the permit for it later.
		const [ from , key_hash ] = permit.change.get( uuid ) ?? [];
		if ( from ? Crypt.shortHash( sealed.key ) !== key_hash : !permit.create || Crypt.madeDoc( permit.action , this.id , id ) !== uuid ) return null;
		return this.isPassed( { uuid , sealed } , from ?? 0 ) ? null : permit.sign;
	}

	// isPassed says whether a device changed a doc after a lambda was allowed to, at the
	// revision `from`. Each change by a device gives the doc a new key. So the lambda cannot
	// have changed it after that, also if another one did.
	isPassed( { uuid , sealed } , from ) {
		const known = this.docs.get( uuid )?.item;
		return Boolean( known?.sealed ) && known.revision >= from && known.sealed.key !== sealed.key;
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

	// filesKeysOf gives the keys that files of a doc were attached with, the oldest first, and
	// last the one for new files. That one follows from the doc's own key. So what is attached
	// after a device gave the doc a new one does not open with anything from before.
	filesKeysOf( { id , uuid , sealed } ) {
		try {
			const key = this.keyOf( { uuid , sealed } );
			try {
				const older = sealed.files_keys ? Crypt.open( key , "doc.files" , [ uuid ] , Crypt.fromBase64( sealed.files_keys ) ) : new Uint8Array();
				if ( older.length % 32 !== 0 ) throw new CannotOpen();
				const keys = Array.from( { length: older.length / 32 } , ( _ , at ) => older.slice( at * 32 , at * 32 + 32 ) );
				Crypt.wipe( older );
				return [ ...keys , Crypt.subkey( key , "doc.files-key" ) ];
			} finally {
				Crypt.wipe( key );
			}
		} catch ( error ) {
			console.error( error );
			throw this.bad( id );
		}
	}

	// seal makes the next state of a doc, or a new one with that ID. It gives the item as
	// the host will have it.
	async seal( before , id , data , deleted , action ) {
		const { newest , all } = this.keys;
		const [ uuid , revision ] = before ? [ before.uuid , before.revision + 1 ] : [ Transport.newId() , 1 ];
		// The key is always a new one. A lambda may have opened the doc, and then the host saw
		// the one before.
		const key = Crypt.random( 32 );
		const wrapped = Crypt.seal( Keys.forCollection( all.get( newest ) , this.id ) , "doc.key.account" , [ this.id , uuid , newest ] , key );
		const body = Crypt.seal( key , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
		// The files of a deleted doc go with it.
		const known = before && !deleted ? this.filesKeysOf( before ) : [];
		const older = Crypt.join( ...before?.sealed.new_files ? known : known.slice( 0 , -1 ) );
		const files_keys = older.length > 0 && Crypt.base64( Crypt.seal( key , "doc.files" , [ uuid ] , older ) );
		Crypt.wipe( key , older , ...known );
		const item = { id: id ?? uuid , uuid , revision , deleted };
		const sealed = { action , key: Crypt.base64( wrapped ) , key_number: newest , body: Crypt.base64( body ) , ...files_keys && { files_keys } };
		sealed.signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "doc.change" , this.fields( item , sealed , wrapped , body ) ) );
		return { ...item , mode: "end-to-end" , owner: this.account , sealed };
	}

	// proofOf goes along with a signed mode. The browsers at another app's address can sign one
	// too, but they do not have the key of this collection.
	proofOf( key , signature ) {
		return Crypt.base64( Crypt.hash( Crypt.subkey( Keys.forCollection( key , this.id ) , "collection.proof" ) , signature ) );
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
				Object.assign( this , { position: 0 , isBack: true } );
				part = { more: true };
				continue;
			}
			if ( part.more && part.last <= this.position ) throw this.bad( "" );
			await this.take( part , asked , takesPlain );
			this.position = part.last;
		} while ( part.more );
		this.save();
	}

	// saveNew keeps what is not kept yet, so that it also counts after a new start.
	saveNew() {
		if ( [ ...this.docs.values() ].some( ( { isKept } ) => !isKept ) ) this.save();
	}

	// save keeps the copy in the browser. Nobody waits for it.
	save() {
		if ( this.isWaiting ) return;
		this.isWaiting = true;
		this.saving = this.saving.then( async () => {
			this.isWaiting = false;
			const head = { position: this.position , mode_number: this.modeNumber , mode_sure: this.modeSure };
			const docs = [ ...this.docs.values() ];
			const { isBack } = this;
			this.isBack = false;
			if ( await Store.write( this.id , head , docs , isBack ) ) for ( const doc of docs ) doc.isKept = true;
			else this.isBack ||= isBack;
		} );
	}
}
