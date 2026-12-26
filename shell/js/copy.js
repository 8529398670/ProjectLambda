// The docs of one collection as this tab knows them, and the checks that the host is
// honest about them. What it gives has to be signed, has to be what was asked for, and
// is never older than what was seen before.
class Copy {
	// Goes up with everything that is asked and learned, to tell which came first.
	static clock = 0;
	// How far the clocks of this device and the host can be apart, in milliseconds.
	static CLOCKS = 10 * 60 * 1000;

	constructor( id , instance , account ) {
		// `docs` has { item , at , data , isKept } by UUID. An item is what the host gave.
		Object.assign( this , { id , instance , account , docs: new Map() , ids: new Map() , keys: null } );
		// Where the browser keeps it. Another account in the same instance has the same collection.
		this.place = `${id} ${account}`;
		// Up to which change this tab has everything, and the number of the newest signed
		// mode that was seen.
		Object.assign( this , { position: 0 , modeNumber: 0 , isBack: false } );
		// The number of the newest mode that was signed with what was the newest key then.
		this.modeSure = 0;
		// Whether a doc was seen that the host cannot open.
		this.hasSealed = false;
		// After how many seconds without a change its docs delete themselves, if they do.
		this.deleteAfter = null;
		this.loading = null;
		this.running = Promise.resolve();
		this.waiting = null;
		this.saving = Promise.resolve();
	}

	// load takes what the browser kept. That was checked before it was kept.
	load() {
		this.loading ??= Store.read( this.place ).then( ( kept ) => {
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
		if ( !doc || !this.isThere( doc ) ) return null;
		if ( this.isDoubted( doc.item ) ) throw this.bad( id );
		return doc;
	}

	isThere( { item } ) {
		return !item.deleted && !( item.expired && !this.isDoubted( item ) ) && !this.isOver( item );
	}

	// isOver says whether the time of a doc that deletes itself is past. With `slack` it is
	// also if the clock of the host can be that far ahead. Nobody signs that time.
	isOver( { delete_at , changed_at } , slack = 0 ) {
		const ends = [ delete_at && Date.parse( delete_at ) , this.deleteAfter && Date.parse( changed_at ) + this.deleteAfter * 1000 ].filter( Boolean );
		return ends.length > 0 && Math.min( ...ends ) <= Date.now() + slack;
	}

	// isDoubted says whether the host let a doc end that had no time of its own, as far as this
	// browser knew.
	isDoubted( { had_no_end } ) {
		return had_no_end === true && !this.deleteAfter;
	}

	// isGone says whether the ID of a doc can belong to another one now.
	isGone( { item } ) {
		return item.deleted || !this.isDoubted( item ) && ( item.expired || this.isOver( item , Copy.CLOCKS ) );
	}

	// isHidden says whether the host has to give a doc that it left out after `asked`.
	isHidden( id , asked ) {
		const doc = this.docs.get( this.ids.get( id ) );
		return Boolean( doc ) && doc.at < asked && !this.isGone( doc );
	}

	// isReplaced says whether an item has the ID of another doc that was there before.
	isReplaced( { id , uuid } ) {
		const old = this.ids.get( id );
		return old !== undefined && old !== uuid && !this.isGone( this.docs.get( old ) );
	}

	bad( id ) {
		return new HostError( 500 , { code: "bad_doc" , message: "The host gave a doc that is not right." , source: "host" , details: { id: String( id ) } } );
	}

	put( item ) {
		// Who can read it shows in the doc itself, whatever the host says.
		const mode = item.sealed ? "end-to-end" : "host-readable";
		const doc = { item: { ...item , mode } , at: ++Copy.clock , data: undefined , isKept: false };
		this.docs.set( item.uuid , doc );
		// What is deleted takes no ID from a doc that has it now.
		const holder = this.docs.get( this.ids.get( item.id ) );
		if ( !holder || holder === doc || !item.deleted && !item.expired || this.isGone( holder ) ) this.ids.set( item.id , item.uuid );
		if ( item.sealed ) this.hasSealed = true;
		return doc;
	}

	// take checks items that were asked for at a time and keeps them. `takesPlain` says
	// whether docs that the host can read belong here. `permits` are those of the lambdas
	// that changed some of them.
	async take( { items , permits = {} } , asked , takesPlain ) {
		// Of one whose time is over nothing can be left but that.
		items = items.filter( ( item ) => !item.expired || item.sealed || takesPlain && !this.docs.get( item.uuid )?.item.sealed || this.end( item , asked ) );
		const checked = new Map();
		const permitOf = ( id ) => {
			if ( !checked.has( id ) ) checked.set( id , this.readPermit( id , permits[ id ] ) );
			return checked.get( id );
		};
		await Promise.all( items.map( async ( item ) => {
			if ( this.isSame( item ) || this.isLate( item , asked ) ) return;
			const isRight = item.sealed ? await this.isSigned( item , permitOf ) : takesPlain && "data" in item || takesPlain && ( item.deleted === true || item.expired === true );
			if ( !isRight && !this.isLate( item , asked ) ) throw this.bad( item.id );
		} ) );
		const allowed = new Map();
		for ( const { uuid , sealed } of items ) if ( sealed?.permit ) allowed.set( uuid , ( await permitOf( sealed.permit ) )?.change.get( uuid )?.[ 0 ] ?? 0 );
		for ( const { change , ...item } of items ) {
			const [ known , uuid ] = [ this.docs.get( item.uuid ) , this.ids.get( item.id ) ];
			if ( this.isSame( item ) || this.isLate( item , asked ) ) continue;
			const isOther = uuid && uuid !== item.uuid && !item.deleted && !item.expired && this.isReplaced( item );
			if ( isOther || known && known.item.id !== item.id ) throw this.bad( item.id );
			if ( known?.item.sealed && !item.sealed ) throw this.bad( item.id );
			// Nobody writes with an older key again, except a device that was removed.
			if ( known?.item.sealed && item.revision > known.item.revision && item.sealed.key_number < known.item.sealed.key_number ) throw this.bad( item.id );
			// This tab can have changed the doc during the check.
			if ( item.sealed?.permit && this.isPassed( item , allowed.get( item.uuid ) ) ) throw this.bad( item.id );
			if ( known && ( item.revision < known.item.revision || item.revision === known.item.revision && item.sealed && !this.isNews( item ) ) ) throw this.bad( item.id );
			this.put( item.expired ? { ...item , ...this.hadNoEnd( item ) } : item );
		}
	}

	hadNoEnd( { uuid , revision } ) {
		const known = this.docs.get( uuid )?.item;
		const had_no_end = known !== undefined && known.revision === revision && ( known.had_no_end ?? ( !known.delete_at && !this.deleteAfter ) );
		return had_no_end && { had_no_end };
	}

	// end marks a doc whose time is over, if the host has nothing else of it any more.
	end( item , asked ) {
		const known = this.docs.get( item.uuid );
		if ( !known || known.at > asked ) return false;
		if ( known.item.id !== item.id || item.revision < known.item.revision ) throw this.bad( item.id );
		if ( !known.item.deleted && !known.item.expired ) this.put( { ...known.item , ...this.hadNoEnd( item ) , revision: item.revision , expired: true } );
		return false;
	}

	// isLate says whether this tab learned of something newer while the host was answering.
	isLate( { uuid , id , revision , sealed , expired } , asked ) {
		const known = this.docs.get( uuid );
		if ( known?.item.id !== id || known.at <= asked ) return false;
		return revision < known.item.revision || revision === known.item.revision && ( Boolean( known.item.sealed?.new_files ) && !sealed?.new_files || Boolean( known.item.expired ) && !expired );
	}

	isSame( item ) {
		if ( !this.isSameDoc( item ) ) return false;
		const known = this.docs.get( item.uuid ).item;
		return Boolean( known.sealed.new_files ) === Boolean( item.sealed.new_files ) && Boolean( known.expired ) === Boolean( item.expired );
	}

	// isNews says whether all that is new is that files were attached with the key that the doc
	// has, or that its time is over. That is not signed: the first only decides whether the
	// key is kept, and no device is there for the second.
	isNews( item ) {
		if ( !this.isSameDoc( item ) ) return false;
		const known = this.docs.get( item.uuid ).item;
		return ( !known.sealed.new_files || item.sealed.new_files === true ) && ( !known.expired || item.expired === true );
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
	async signerOf( { id , uuid , sealed } , key , permitOf , isOld ) {
		if ( !sealed.permit ) return key.sign;
		const permit = await permitOf( sealed.permit );
		// A lambda gets keys as new as the permit at most. With an older permit, it is from a
		// device that was removed.
		if ( !permit || permit.action !== sealed.action || permit.key_number < sealed.key_number ) return null;
		// A lambda leaves the key of a doc as it is, and does not get to know another one. So
		// nobody who was not there during the call can use the permit for it later.
		const [ from , key_hash ] = permit.change.get( uuid ) ?? [];
		if ( from ? Crypt.shortHash( sealed.key ) !== key_hash : !permit.create || Crypt.madeDoc( permit.action , this.id , id ) !== uuid ) return null;
		return !isOld && this.isPassed( { uuid , sealed } , from ?? 0 ) ? null : permit.sign;
	}

	// isPassed says whether a device changed a doc after a lambda was allowed to, at the
	// revision `from`. Each change by a device gives the doc a new key. So the lambda cannot
	// have changed it after that, also if another one did.
	isPassed( { uuid , sealed } , from ) {
		const known = this.docs.get( uuid )?.item;
		return Boolean( known?.sealed ) && known.revision >= from && known.sealed.key !== sealed.key;
	}

	// isSigned checks one state of a doc. An old one can be from before a device changed it.
	async isSigned( item , permitOf , isOld = false ) {
		try {
			const { sealed } = item;
			const key = await this.keyNumbered( sealed.key_number );
			if ( !key || item.owner !== this.account ) return false;
			const signer = await this.signerOf( item , key , permitOf , isOld );
			if ( !signer ) return false;
			const [ wrapped , body , signature ] = [ sealed.key , sealed.body , sealed.signature ].map( ( text ) => Crypt.fromBase64( text ) );
			return await Crypt.check( signer , "doc.change" , this.fields( item , sealed , wrapped , body ) , signature );
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			return false;
		}
	}

	// openOld checks an earlier state of a doc and opens it. It has to be older than what this
	// tab knows, or be the state that a doc had when its time was over.
	async openOld( item , permits = {} ) {
		const known = this.docs.get( item.uuid )?.item;
		if ( !known || known.id !== item.id || !( item.revision < known.revision || known.expired && item.revision === known.revision ) ) throw this.bad( item.id );
		if ( Boolean( known.sealed ) !== Boolean( item.sealed ) ) throw this.bad( item.id );
		// In the trash it says when it was deleted, and nobody signed that.
		item = { ...item , deleted: false };
		if ( item.sealed && !await this.isSigned( item , ( id ) => this.readPermit( id , permits[ id ] ) , true ) ) throw this.bad( item.id );
		return this.read( item );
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

	// openNotes checks and opens what the host kept about changes of a doc, the last one first.
	openNotes( { id , uuid , revision } , notes , permitOf ) {
		return Promise.all( notes.map( async ( { action , key , key_number , permit , note , signature , ...rest } , at ) => {
			try {
				if ( !( rest.revision <= revision ) || at > 0 && !( rest.revision < notes[ at - 1 ].revision ) ) throw new CannotOpen();
				const account = await this.keyNumbered( key_number );
				const sealed = { action , key , key_number , permit };
				const signer = account && await this.signerOf( { id , uuid , sealed } , account , permitOf , true );
				const bytes = Crypt.fromBase64( note );
				if ( !signer || !await Crypt.check( signer , "doc.undo" , this.noteFields( uuid , rest.revision , action , key_number , bytes ) , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
				const opened = Crypt.open( this.keyOf( { uuid , sealed } ) , "doc.undo" , [ uuid , rest.revision , action ] , bytes );
				return Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( opened ) );
			} catch ( error ) {
				if ( error instanceof HostError ) throw error;
				console.error( error );
				throw this.bad( id );
			}
		} ) );
	}

	// noteFields are what the signature of a note is about.
	noteFields( uuid , revision , action , key_number , note ) {
		return [ this.instance , this.id , uuid , this.account , revision , action , key_number , Crypt.hash( null , note ) ];
	}

	// seal makes the next state of a doc, or a new one with that ID. It gives the item as the
	// host will have it, and in `note` how the change is taken back. `about` has the name of the
	// doc and the changes, or is null in a collection where nothing is.
	async seal( before , id , data , deleted , { action_id: action , label } , about ) {
		const { newest , all } = this.keys;
		const [ uuid , revision ] = before ? [ before.uuid , before.revision + 1 ] : [ Transport.newId() , 1 ];
		// The key is always a new one. A lambda may have opened the doc, and then the host saw
		// the one before.
		const key = Crypt.random( 32 );
		const wrapped = Crypt.seal( Keys.forCollection( all.get( newest ) , this.id ) , "doc.key.account" , [ this.id , uuid , newest ] , key );
		const body = Crypt.seal( key , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
		// Those of a deleted doc too, so that it can come back with its files.
		const known = before ? this.filesKeysOf( before ) : [];
		const older = Crypt.join( ...before?.sealed.new_files ? known : known.slice( 0 , -1 ) );
		const files_keys = older.length > 0 && Crypt.base64( Crypt.seal( key , "doc.files" , [ uuid ] , older ) );
		const signer = all.get( newest ).signer;
		const note = {};
		if ( about ) {
			const text = JSON.stringify( { ...label && { label } , name: about.name , changes: about.changes } );
			const bytes = Crypt.seal( key , "doc.undo" , [ uuid , revision , action ] , Crypt.utf8( text ) );
			note.note = Crypt.base64( bytes );
			note.note_signature = Crypt.base64( await Crypt.sign( signer , "doc.undo" , this.noteFields( uuid , revision , action , newest , bytes ) ) );
			if ( about.changes.length === 0 ) note.same = true;
		}
		Crypt.wipe( key , older , ...known );
		const item = { id: id ?? uuid , uuid , revision , deleted };
		const sealed = { action , key: Crypt.base64( wrapped ) , key_number: newest , body: Crypt.base64( body ) , ...files_keys && { files_keys } };
		sealed.signature = Crypt.base64( await Crypt.sign( signer , "doc.change" , this.fields( item , sealed , wrapped , body ) ) );
		return { item: { ...item , mode: "end-to-end" , owner: this.account , sealed } , note };
	}

	// learn takes a state that this tab made and the host has saved.
	learn( item , { created_at , changed_at } ) {
		if ( !( this.docs.get( item.uuid )?.item.revision >= item.revision ) ) this.put( { ...item , created_at , changed_at } );
		this.saveNew();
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
			if ( await Store.write( this.place , head , docs , isBack ) ) for ( const doc of docs ) doc.isKept = true;
			else this.isBack ||= isBack;
		} );
	}
}
