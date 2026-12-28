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
		// Up to where this tab has every change, in the words of the host, and the number of the
		// newest signed mode that was seen.
		Object.assign( this , { position: "" , modeNumber: 0 } );
		// The lists that the account is on, and how the host is asked about them.
		Object.assign( this , { lists: null , ask: null } );
		// Asks the person whether the host can read the collection.
		this.allow = null;
		// The number of the newest mode that was signed with what was the newest key then.
		this.modeSure = 0;
		// Whether a doc was seen that the host cannot open.
		this.hasSealed = false;
		// Whether nothing of its docs may stay in the browser.
		this.isOff = false;
		// After how many seconds without a change its docs delete themselves, if they do.
		this.deleteAfter = null;
		// Which writing of its docs in the browser this one goes on with.
		this.epoch = undefined;
		this.loading = null;
		this.running = Promise.resolve();
		this.waiting = null;
		this.saving = Promise.resolve();
	}

	// load takes what the browser kept. That was checked before it was kept.
	load() {
		this.loading ??= Store.read( this.place ).then( ( kept ) => {
			if ( !kept ) return;
			// It was a number once. Then everything comes again, once.
			if ( typeof kept.head.position === "string" ) this.position = kept.head.position;
			if ( kept.head.has_sealed ) this.hasSealed = true;
			this.epoch = kept.head.epoch;
			this.modeNumber = Math.max( this.modeNumber , kept.head.mode_number );
			this.modeSure = Math.max( this.modeSure , kept.head.mode_sure ?? 0 );
			for ( const item of kept.docs ) {
				// Another request may have been faster.
				if ( !( this.docs.get( item.uuid )?.item.revision >= item.revision ) ) this.put( item ).isKept = true;
			}
		});
		return this.loading;
	}

	// open gets all that is needed to open docs.
	async open( fresh = false ) {
		await this.load();
		this.keys = await Keys.of( this.account , fresh );
		this.lists = Shared.of( this.account , this.keys );
		// What is kept here can only be opened with its list.
		await this.openLists( [ ...this.docs.values() ].map( ( { item } ) => item ) );
	}

	// openLists gets the lists of docs, as new as the docs say. Docs of a list that the account is
	// not on any more go.
	async openLists( items ) {
		const wanted = new Map();
		for ( const { list , sealed } of items ) {
			if ( list && sealed && !( wanted.get( list.id ) >= list.number ) ) wanted.set( list.id , list.number );
		}
		if ( wanted.size === 0 ) return;
		await this.lists.load( this.ask , [ ...wanted ].map( ( [ id , number ] ) => ( { id , number } ) ) );
		// The host says what the account can do as it is now. If that is something else, a list or a
		// group is newer than what this tab has.
		const stale = new Set( items.filter( ( { list , sealed , can } ) => list && sealed && can && this.lists.rights( list.id )?.can !== can ).map( ( { list } ) => list.id ) );
		if ( stale.size > 0 ) await this.lists.load( this.ask , [ ...stale ].map( ( id ) => ( { id } ) ) , true );
		for ( const id of wanted.keys() ) if ( !this.lists.newest( id ) ) this.loseList( id );
	}

	loseList( id ) {
		for ( const { item } of [ ...this.docs.values() ] ) if ( item.list?.id === id ) this.lose( item );
	}

	// lose leaves nothing of a doc that the account cannot read any more, but which revision this
	// browser has seen.
	lose( { id , uuid , revision , list } ) {
		this.put( { id , uuid , revision , list , lost: true } );
	}

	find( id ) {
		const doc = this.docs.get( this.ids.get( id ) );
		if ( !doc || !this.isThere( doc ) ) return null;
		if ( this.isDoubted( doc.item ) ) throw this.bad( id );
		return doc;
	}

	isThere( { item } ) {
		return !item.deleted && !item.lost && !( item.expired && !this.isDoubted( item ) ) && !this.isOver( item );
	}

	// isBroken says whether somebody else on the list of a doc left something there that cannot be
	// shown. Lists go on without it, and whoever asks for it is told.
	isBroken( doc ) {
		if ( !doc.item.list || !doc.item.sealed ) return false;
		try { this.dataOf( doc ); return false; } catch { return true; }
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
		return item.deleted || item.lost || !this.isDoubted( item ) && ( item.expired || this.isOver( item , Copy.CLOCKS ) );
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
		if ( !holder || holder === doc || !item.deleted && !item.expired && !item.lost || this.isGone( holder ) ) this.ids.set( item.id , item.uuid );
		if ( item.sealed ) this.hasSealed = true;
		return doc;
	}

	// take checks items that were asked for at a time and keeps them. `takesPlain` says
	// whether docs that the host can read belong here. What else came along proves
	// who changed some of them.
	async take( { items , ...given } , asked , takesPlain ) {
		// Of one whose time is over nothing can be left but that.
		items = items.filter( ( item ) => !item.expired || item.sealed || takesPlain && !this.docs.get( item.uuid )?.item.sealed || this.end( item , asked ) );
		// Somebody else shares it from before the collection became end-to-end. It comes once a
		// browser of theirs has sealed it.
		items = items.filter( ( item ) => takesPlain || item.sealed || !item.list || item.owner === this.account || this.docs.has( item.uuid ) );
		// One that the host could read was deleted before it could not any more. Leaving it out would
		// say the same.
		const wasPlain = ( { uuid } ) => this.docs.get( uuid )?.item.sealed === undefined;
		items = items.filter( ( item ) => takesPlain || item.sealed || !item.deleted || this.docs.has( item.uuid ) );
		const proofs = this.proofsOf( given );
		// Whoever manages a doc can let the host read it, and everybody who has it says for
		// themself whether they go along.
		const isOpened = ( { uuid , sealed } ) => !sealed && takesPlain && Boolean( this.docs.get( uuid )?.item.sealed );
		if ( items.some( ( item ) => isOpened( item ) && !item.deleted && !item.expired && !this.isLate( item , asked ) ) ) await this.allow();
		await this.openLists( items );
		await Promise.all( items.map( async ( item ) => {
			if ( this.isSame( item ) || this.isLate( item , asked ) ) return;
			const isRight = item.sealed ? await this.isSigned( item , proofs ) : takesPlain && "data" in item || item.deleted === true && ( takesPlain || wasPlain( item ) ) || takesPlain && item.expired === true;
			if ( !isRight && !this.isLate( item , asked ) ) throw this.bad( item.id );
		}));
		const allowed = new Map();
		for ( const { uuid , sealed } of items ) if ( sealed?.permit ) allowed.set( uuid , ( await proofs.permit( sealed.permit ) )?.change.get( uuid )?.[ 0 ] ?? 0 );
		for ( const { change , can , ...item } of items ) {
			const [ found , uuid ] = [ this.docs.get( item.uuid ) , this.ids.get( item.id ) ];
			if ( found?.item.lost && ( item.revision < found.item.revision || item.id !== found.item.id ) ) throw this.bad( item.id );
			const known = found?.item.lost ? undefined : found;
			if ( this.isSame( item ) && item.list && item.owner !== found.item.owner ) this.put( { ...found.item , owner: item.owner } );
			if ( this.isSame( item ) || this.isLate( item , asked ) ) continue;
			const isOther = uuid && uuid !== item.uuid && !item.deleted && !item.expired && this.isReplaced( item );
			if ( isOther || known && known.item.id !== item.id ) throw this.bad( item.id );
			if ( known?.item.sealed && !item.sealed && !( isOpened( item ) && item.revision > known.item.revision ) ) throw this.bad( item.id );
			// Nobody writes with an older key again, except a device that was removed.
			if ( known?.item.sealed && item.sealed && item.revision > known.item.revision && this.signedBy( item ) === this.signedBy( known.item ) && !item.sealed.right && item.sealed.key_number < this.leastOf( known ) ) throw this.bad( item.id );
			if ( item.sealed && item.revision > ( known?.item.revision ?? 0 ) && !this.mayFollow( item , known ) ) throw this.bad( item.id );
			// This tab can have changed the doc during the check.
			if ( item.sealed?.permit && this.isPassed( item , allowed.get( item.uuid ) ) ) throw this.bad( item.id );
			if ( known && ( item.revision < known.item.revision || item.revision === known.item.revision && item.sealed && !this.isNews( item ) ) ) throw this.bad( item.id );
			const good = item.sealed && this.goodOf( item , known );
			// An API key goes on with what was sealed for it until a browser seals the newest.
			const least = item.sealed?.right && known?.item.sealed && this.signedBy( item ) === this.signedBy( known.item ) && this.leastOf( known );
			this.put( { ...item , ...item.expired && this.hadNoEnd( item ) , ...good && { good } , ...least && { least } } );
		}
	}

	// goodOf gives the last state that counts, if somebody who can only add to a doc did more than
	// that. The host cannot see it. The next change that is allowed counts again.
	goodOf( item , known ) {
		if ( !item.list || !known || known.item.list?.id !== item.list.id ) return null;
		if ( item.revision === known.item.revision ) return known.item.good ?? null;
		if ( this.lists.had( item.list.id , item.list.number , this.signedBy( item ) ).can === "change" ) return null;
		// This browser did not see what was there before.
		if ( !known.item.good && known.item.revision !== item.revision - 1 ) return null;
		const good = known.item.good ?? known.item;
		try { return Copy.isAdded( this.read( good ) , this.read( item ) ) ? null : good; } catch { return good; }
	}

	// signedBy gives the account that changed a doc last.
	signedBy( { by } ) {
		return by ?? this.account;
	}

	// leastOf gives the number of the oldest key with which a device can change a doc now.
	leastOf( { item: { least = 0 , sealed } } ) {
		return Math.max( least , sealed.key_number );
	}

	// proofsOf reads what came along with docs and shows who changed them, each part of it once: the
	// permits of lambdas, and what accounts signed for their API keys.
	proofsOf( { permits = {} , rights = {} , rights_lists: lists = {} } = {} ) {
		const once = ( read ) => {
			const checked = new Map();
			return ( id ) => {
				if ( !checked.has( id ) ) checked.set( id , read( id ) );
				return checked.get( id );
			};
		};
		return {
			permit: once( ( id ) => this.readPermit( id , permits[ id ] ) ),
			right: once( ( id ) => Granting.read( id , rights[ id ] , lists , ( account , number ) => this.signKeyOf( account , number ) ) ),
		};
	}

	// joinProofs adds what came with another part of an answer.
	static joinProofs( all , part ) {
		for ( const name of [ "permits" , "rights" , "rights_lists" ] ) all[ name ] = { ...all[ name ] , ...part[ name ] };
		return all;
	}

	// mayFollow says whether somebody could change a doc in this way: by which list it is under
	// now and was before.
	mayFollow( item , known ) {
		const [ before , by ] = [ known?.item , this.signedBy( item ) ];
		if ( !item.list ) return !before?.list;
		if ( !before ) return true;
		if ( before.list?.id === item.list.id ) return item.list.number >= before.list.number && !( item.deleted && this.lists.had( item.list.id , item.list.number , by ).can === "add" );
		// Only its owner puts a doc under a list, and whoever manages that takes it to another one.
		return by === before.owner || Boolean( before.list && this.lists.had( before.list.id , before.list.number , by )?.manages );
	}

	// isAdded says whether nothing but items at the end of lists is new.
	static isAdded( before , after ) {
		if ( Array.isArray( before ) && Array.isArray( after ) ) return before.length <= after.length && before.every( ( one , at ) => JSON.stringify( one ) === JSON.stringify( after[ at ] ) );
		if ( !Fields.isObject( before ) || !Fields.isObject( after ) ) return JSON.stringify( before ) === JSON.stringify( after );
		const names = Object.keys( after );
		return names.length === Object.keys( before ).length && names.every( ( name ) => Object.hasOwn( before , name ) && this.isAdded( before[ name ] , after[ name ] ) );
	}

	hadNoEnd( { uuid , revision } ) {
		const known = this.docs.get( uuid )?.item;
		const had_no_end = known !== undefined && known.revision === revision && ( known.had_no_end ?? ( !known.delete_at && !this.deleteAfter ) );
		return had_no_end && { had_no_end };
	}

	// end marks a doc whose time is over, if the host has nothing else of it any more.
	end( item , asked ) {
		const known = this.docs.get( item.uuid );
		if ( !known || known.item.lost || known.at > asked ) return false;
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

	isSameDoc( item ) {
		const { uuid , id , revision , deleted , sealed } = item;
		const known = this.docs.get( uuid )?.item;
		const same = known?.sealed && sealed && known.id === id && known.revision === revision && !known.deleted === !deleted;
		return Boolean( same ) && known.list?.id === item.list?.id && [ "action" , "key" , "key_number" , "body" , "files_keys" , "signature" , "permit" , "lambda" , "right" ].every( ( name ) => known.sealed[ name ] === sealed[ name ] );
	}

	// fields are what a doc's signature is about.
	fields( item , { action , key_number , files_keys = "" } , key , body ) {
		const { id , uuid , revision , deleted = false , list } = item;
		return [ this.instance , this.id , uuid , this.signedBy( item ) , ...list ? [ list.id , list.number , list.secret ] : [] , revision , deleted , action , key_number , key , body , Crypt.fromBase64( files_keys ) , id ];
	}

	// signKeyOf gives the public key of an account with a number, or null if there is none that
	// this browser takes for theirs.
	async signKeyOf( account , number ) {
		if ( account === this.account ) return ( await this.keyNumbered( number ) )?.sign ?? null;
		return Trust.signerOf( this.account , this.ask , account , number );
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

	// readPermit gives what an account let a lambda do in one call. It is null if that account
	// did not sign it.
	async readPermit( id , { text , signature , key_number } ) {
		if ( Crypt.shortHash( text ) !== id ) return null;
		const permit = JSON.parse( text );
		if ( permit.instance !== this.instance ) return null;
		const signer = await this.signKeyOf( permit.account , key_number );
		if ( !signer || !await Crypt.check( signer , "lambda.permit" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		const { change = {} , create = false } = permit.collections[ this.id ] ?? {};
		return { account: permit.account , action: permit.action , key_number , sign: Crypt.fromBase64( permit.sign ) , change: new Map( Object.entries( change ) ) , create };
	}

	// signerOf gives the public key that has to have signed a doc's last change: the
	// account's, or that of a lambda or an API key which was allowed to make it.
	async signerOf( item , proofs , isOld ) {
		const { id , uuid , sealed } = item;
		// The owner has to have picked that the host can open the doc. Then a lambda needs nothing
		// from a device.
		if ( sealed.lambda ) return await Picks.takes( this , item , isOld ) ? Crypt.fromBase64( sealed.lambda ) : null;
		if ( sealed.right ) {
			const found = await proofs.right( sealed.right );
			// What a key changed that was stopped is signed again by its account. Only old states of docs
			// are left as they were.
			if ( !found || found.right.account !== this.signedBy( item ) ) return null;
			const may = Right.may( found.right , this.id );
			// A lambda that can only add made the doc in the call that it names, and nothing after that.
			const isAdded = () => item.revision === 1 && !item.list && !item.deleted && Crypt.madeDoc( sealed.action , this.id , id ) === uuid;
			const isRight = may === "change" ? isOld || item.deleted || found.isNow : may === "add" && isAdded() && ( isOld || found.isNow );
			return isRight ? Crypt.fromBase64( found.right.sign ) : null;
		}
		if ( !sealed.permit ) return this.signKeyOf( this.signedBy( item ) , sealed.key_number );
		const permit = await proofs.permit( sealed.permit );
		// A lambda gets keys as new as the permit at most. With an older permit, it is from a
		// device that was removed.
		if ( !permit || permit.account !== this.signedBy( item ) || permit.action !== sealed.action || permit.key_number < sealed.key_number ) return null;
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
	async isSigned( item , proofs , isOld = false ) {
		try {
			const { sealed } = item;
			if ( !this.isUnder( item ) ) return false;
			const signer = await this.signerOf( item , proofs , isOld );
			if ( !signer ) return false;
			const [ wrapped , body , signature ] = [ sealed.key , sealed.body , sealed.signature ].map( ( text ) => Crypt.fromBase64( text ) );
			return await Crypt.check( signer , item.list ? "doc.shared" : "doc.change" , this.fields( item , sealed , wrapped , body ) , signature );
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			return false;
		}
	}

	// isUnder says whether a doc is this account's alone, or under a list where whoever changed it
	// could do that. A device uses the secret of that version. A lambda leaves an older one,
	// and an API key has an older one until a browser seals the newest for it.
	isUnder( item ) {
		const { list , sealed } = item;
		if ( !list ) return item.owner === this.account && this.signedBy( item ) === this.account;
		const version = this.lists.lists.get( list.id )?.versions[ list.number - 1 ]?.list;
		const right = version && this.lists.had( list.id , list.number , this.signedBy( item ) );
		if ( !right || right.can === "read" ) return false;
		return sealed.permit || sealed.lambda || sealed.right ? list.secret <= version.secret.number : list.secret === version.secret.number;
	}

	// openOld checks an earlier state of a doc and opens it. It has to be older than what this
	// tab knows, or be the state that a doc had when its time was over.
	async openOld( item , proofs = this.proofsOf() ) {
		const known = this.docs.get( item.uuid )?.item;
		if ( !known || known.id !== item.id || !( item.revision < known.revision || known.expired && item.revision === known.revision ) ) throw this.bad( item.id );
		if ( Boolean( known.sealed ) !== Boolean( item.sealed ) ) throw this.bad( item.id );
		// In the trash it says when it was deleted, and nobody signed that.
		item = { ...item , deleted: false };
		if ( item.sealed ) await this.openLists( [ item ] );
		if ( item.sealed && !await this.isSigned( item , proofs , true ) ) throw this.bad( item.id );
		return this.read( item );
	}

	// dataOf opens a doc, once.
	dataOf( doc ) {
		if ( doc.data === undefined ) doc.data = this.read( doc.item );
		return doc.data;
	}

	read( item ) {
		if ( item.good ) return this.read( item.good );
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

	keyOf( { uuid , sealed , list } ) {
		if ( list ) return Crypt.open( this.lists.forCollection( list.id , list.secret , this.id ) , "doc.key.list" , [ this.id , uuid , list.id , list.secret ] , Crypt.fromBase64( sealed.key ) );
		const key = this.keys.all.get( sealed.key_number );
		const [ fields , wrapped ] = [ [ this.id , uuid , sealed.key_number ] , Crypt.fromBase64( sealed.key ) ];
		// Only a lambda seals a key to the public half.
		if ( wrapped[ 0 ] === Crypt.HYBRID ) return Crypt.openBox( Keys.boxOf( key ) , "doc.key.account" , fields , wrapped );
		return Crypt.open( Keys.forCollection( key , this.id ) , "doc.key.account" , fields , wrapped );
	}

	// filesKeysOf gives the keys that files of a doc were attached with, the oldest first, and
	// last the one for new files. That one follows from the doc's own key. So what is attached
	// after a device gave the doc a new one does not open with anything from before.
	filesKeysOf( { id , uuid , sealed , list } ) {
		try {
			const key = this.keyOf( { uuid , sealed , list } );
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
	async openNotes( { id , uuid , revision } , notes , proofs ) {
		await this.openLists( notes.map( ( { list } ) => ( { list , sealed: true } ) ) );
		return Promise.all( notes.map( async ( { action , key , key_number , permit , lambda , right , note , signature , list , by , ...rest } , at ) => {
			try {
				if ( !( rest.revision <= revision ) || at > 0 && !( rest.revision < notes[ at - 1 ].revision ) ) throw new CannotOpen();
				const sealed = { action , key , key_number , permit , lambda , right };
				const item = { id , uuid , revision: rest.revision , sealed , list , by , owner: this.account };
				const signer = this.isUnder( item ) && await this.signerOf( item , proofs , true );
				const bytes = Crypt.fromBase64( note );
				if ( !signer || !await Crypt.check( signer , list ? "doc.shared-undo" : "doc.undo" , this.noteFields( item , rest.revision , bytes ) , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
				const opened = Crypt.open( this.keyOf( item ) , "doc.undo" , [ uuid , rest.revision , action ] , bytes );
				return Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( opened ) );
			} catch ( error ) {
				if ( error instanceof HostError ) throw error;
				console.error( error );
				throw this.bad( id );
			}
		}));
	}

	// noteFields are what the signature of a note is about.
	noteFields( item , revision , note ) {
		const { uuid , list , sealed: { action , key_number } } = item;
		return [ this.instance , this.id , uuid , this.signedBy( item ) , revision , action , key_number , Crypt.hash( null , note ) , ...list ? [ list.id , list.number ] : [] ];
	}

	// seal makes the next state of a doc, or a new one with that ID. It gives the item as the
	// host will have it, and in `note` how the change is taken back. `about` has the name of the
	// doc and the changes, or is null in a collection where nothing is. `to` is a list that it
	// goes to. Without one, it stays under the one that it has.
	// `had` are the keys of the files of a doc that the host could read until now.
	async seal( before , id , data , deleted , { action_id: action , label } , about , to = before?.list?.id , had = null ) {
		const { newest , all } = this.keys;
		const [ uuid , revision ] = before ? [ before.uuid , before.revision + 1 ] : [ Transport.newId() , 1 ];
		// The key is always a new one. A lambda may have opened the doc, and then the host saw
		// the one before.
		const key = Crypt.random( 32 );
		const list = to && await this.under( to );
		if ( list && before ) await this.checkAdder( to , () => deleted || !Copy.isAdded( this.read( before ) , data ) );
		const shared = list && { list , by: this.account };
		const wrapped = list
			? Crypt.seal( this.lists.forCollection( list.id , list.secret , this.id ) , "doc.key.list" , [ this.id , uuid , list.id , list.secret ] , key )
			: Crypt.seal( Keys.forCollection( all.get( newest ) , this.id ) , "doc.key.account" , [ this.id , uuid , newest ] , key );
		const body = Crypt.seal( key , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
		// Those of a deleted doc too, so that it can come back with its files.
		const known = had ?? ( before ? this.filesKeysOf( before ) : [] );
		const older = Crypt.join( ...had || before?.sealed.new_files ? known : known.slice( 0 , -1 ) );
		const files_keys = older.length > 0 && Crypt.base64( Crypt.seal( key , "doc.files" , [ uuid ] , older ) );
		const signer = all.get( newest ).signer;
		const note = {};
		if ( about ) {
			const text = JSON.stringify( { ...label && { label } , name: about.name , changes: about.changes } );
			const bytes = Crypt.seal( key , "doc.undo" , [ uuid , revision , action ] , Crypt.utf8( text ) );
			note.note = Crypt.base64( bytes );
			note.note_signature = Crypt.base64( await Crypt.sign( signer , list ? "doc.shared-undo" : "doc.undo" , this.noteFields( { uuid , ...shared , sealed: { action , key_number: newest } } , revision , bytes ) ) );
			if ( about.changes.length === 0 ) note.same = true;
		}
		Crypt.wipe( key , older , ...known );
		const item = { id: id ?? uuid , uuid , revision , deleted , ...shared };
		const sealed = { action , key: Crypt.base64( wrapped ) , key_number: newest , body: Crypt.base64( body ) , ...files_keys && { files_keys } };
		sealed.signature = Crypt.base64( await Crypt.sign( signer , list ? "doc.shared" : "doc.change" , this.fields( item , sealed , wrapped , body ) ) );
		return { item: { ...item , mode: "end-to-end" , owner: before?.owner ?? this.account , sealed } , note };
	}

	// checkAdder refuses what is more than adding, for somebody who may only add.
	async checkAdder( list , isMore ) {
		const isTooMuch = () => this.lists.rights( list )?.can === "add" && isMore();
		// Somebody can have allowed more since this tab looked.
		if ( isTooMuch() ) await this.lists.load( this.ask , [ { id: list } ] , true );
		if ( isTooMuch() ) throw new HostError( 403 , { code: "add_only" , message: "You can only add here." , source: "host" } );
	}

	// under gives a list as a doc is saved under it now, if this account can change what is there.
	async under( id ) {
		// Somebody can have given it more since this tab looked.
		if ( ( this.lists.rights( id )?.can ?? "read" ) === "read" ) await this.lists.load( this.ask , [ { id } ] , true );
		const [ list , right ] = [ this.lists.newest( id ) , this.lists.rights( id ) ];
		if ( !right ) throw new HostError( 404 , { code: "not_found" , message: "There is no such doc." , source: "host" } );
		if ( right.can === "read" ) throw new HostError( 403 , { code: "read_only" , message: "You can only read here." , source: "host" } );
		return { id , number: list.number , secret: list.secret.number };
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
			});
		}
		return this.waiting;
	}

	async catchUp( ask , takesPlain ) {
		await this.open();
		let part;
		do {
			const asked = ++Copy.clock;
			part = await ask( "docs.changes" , { after: this.position } );
			// It would go on for ever.
			if ( part.more && part.next === this.position ) throw this.bad( "" );
			this.forget( part.lost );
			await this.lists.load( this.ask , part.lists.filter( ( { id } ) => this.lists.newest( id ) ) );
			await this.take( part , asked , takesPlain );
			this.position = part.next;
		} while ( part.more );
		this.save();
	}

	// forget takes away what the account cannot read any more. The host cannot say that of a doc
	// that nobody else has.
	forget( lost ) {
		for ( const { list , uuid } of lost ) {
			if ( list ) {
				this.loseList( list );
				continue;
			}
			const known = this.docs.get( uuid )?.item;
			if ( known && !known.lost && !known.list ) throw this.bad( known.id );
			if ( known && !known.lost ) this.lose( known );
		}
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
			const head = { position: this.position , mode_number: this.modeNumber , mode_sure: this.modeSure , epoch: this.epoch };
			const docs = [ ...this.docs.values() ];
			if ( this.isOff ) {
				// Which revisions there were still says when the host gives an older one.
				const left = docs.filter( ( { item } ) => item.sealed || item.lost ).map( ( { item: { id , uuid , revision , list } } ) => ( { item: { id , uuid , revision , list , lost: true } , isKept: false } ) );
				await Store.write( this.place , { ...head , position: "" , has_sealed: this.hasSealed } , left );
				return;
			}
			const written = await Store.write( this.place , head , docs );
			if ( !written ) return;
			this.epoch = written.epoch;
			for ( const doc of docs ) doc.isKept = true;
		});
	}
}
