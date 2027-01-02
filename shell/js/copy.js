// The docs of one collection as this tab knows them, and the checks that the host is
// honest about them. What it gives has to be signed, has to be what was asked for, and
// is never older than what was seen before.
class Copy {
	// Goes up with everything that is asked and learned, to tell which came first.
	static clock = 0;
	// How far the clocks of this device and the host can be apart, in milliseconds.
	static CLOCKS = 10 * 60 * 1000;
	// What the host can say of a doc. Everything else in an item is what this browser noted itself.
	static GIVEN = [ "id" , "uuid" , "revision" , "mode" , "deleted" , "expired" , "owner" , "by" , "side" , "list" , "sealed" , "data" , "can" , "change" , "created_at" , "changed_at" , "delete_at" , "kept_at" ];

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
		// The keys of accounts that docs were carried from, by their UUIDs.
		this.keysThere = new Map();
		// Asks the person whether the host can read the collection.
		this.allow = null;
		// The number of the newest mode that was signed with what was the newest key then.
		this.modeSure = 0;
		// The signature of the newest one, because only one mode can have its number.
		this.modeSign = null;
		// Since when this tab has had every change, by the clock of this device.
		this.syncedAt = 0;
		// Whether a doc was seen that the host cannot open.
		this.hasSealed = false;
		// The UUIDs of the docs that only follow those of somebody else.
		this.mirrored = new Set();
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
			if ( kept.head.mode_number > this.modeNumber ) this.modeSign = kept.head.mode_sign ?? null;
			this.syncedAt = Copy.timeOf( kept.head.synced_at ) || this.syncedAt;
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
		await Trust.note( this.account , this.keys.newest );
		this.lists = Shared.of( this.account , this.keys );
		await this.openMerged();
		// What is kept here can only be opened with its list.
		await this.openLists( [ ...this.docs.values() ].map( ( { item } ) => item ) );
	}

	// openMerged gets the keys of accounts that were merged into this one. What they signed last is sealed
	// with those.
	async openMerged( isFresh = false ) {
		if ( isFresh ) await Trust.anew( this.account , this.ask , [ this.account ] );
		else await Trust.of( this.account , this.ask , [ this.account ] );
		for ( const { account } of Trust.behind( this.account , this.account , true ) ) {
			if ( !this.keysThere.has( account ) ) this.keysThere.set( account , await Keys.of( account ) );
		}
	}

	// openAgain does that for a doc that another account signed, and not for each one of many.
	openAgain() {
		if ( !this.openedAgain || performance.now() - this.openedAgain.at > Trust.AGAIN ) this.openedAgain = { at: performance.now() , done: this.openMerged( true ) };
		return this.openedAgain.done;
	}

	// isMine says whether an account is this one, or was merged into it once.
	isMine( account ) {
		return account === this.account || Trust.behind( this.account , this.account , true ).some( ( one ) => one.account === account );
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
	// browser has seen, and who could change it.
	lose( item ) {
		if ( !item.lost ) this.put( this.lostOf( item ) );
	}

	lostOf( item ) {
		return Copy.leftOf( item , this.account , this.syncedAt );
	}

	// timeOf gives when this browser had every change, or 0 if the clock was wrong then or is now.
	static timeOf( at ) {
		return at <= Date.now() ? at : 0;
	}

	// leftOf does that for a doc of an account that is not open.
	static leftOf( item , account , synced_at = 0 ) {
		if ( item.lost ) return item;
		const { id , uuid , revision , list , owner , by = account , sealed } = item;
		return { id , uuid , revision , list , lost: true , synced_at , ...sealed && { owner , by , least: this.leastOf( item ) , was_signed: sealed.signature } };
	}

	// isAfterLost says whether a doc that comes back can be what became of the one that was lost. If it is
	// under another list now, this browser may not get to see any more who managed the one before.
	isAfterLost( item , lost , number ) {
		if ( item.id !== lost.id || item.revision < lost.revision ) return false;
		if ( !lost.was_signed ) return true;
		if ( !item.sealed ) return item.revision > lost.revision;
		if ( item.revision === lost.revision ) return item.sealed.signature === lost.was_signed || this.isReturned( item , lost );
		if ( this.signedBy( item ) === lost.by && number < lost.least ) return false;
		if ( !item.list ) return !lost.list || this.isReturned( item , lost );
		return item.list.id !== lost.list?.id || this.mayFollow( item , { item: lost } );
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
		// Whoever brings it back has to get what it was.
		const before = this.docs.get( item.uuid )?.item;
		const isLast = before?.sealed && !before.deleted && before.revision === item.revision - 1;
		const isAgain = before?.deleted && before.revision === item.revision;
		const was = item.deleted && ( isLast ? before.sealed.signature : isAgain && before.was ) || item.was;
		const was_good = item.deleted && ( isLast ? before.good : isAgain && before.was_good ) || item.was_good;
		// One that came from a merged account goes back there, also after this account changed it.
		const from = before && !before.lost && ( before.side ?? this.signedBy( before ) );
		const side = item.side ?? ( from && from !== this.account && !item.list && !before.list ? from : undefined );
		const doc = { item: { ...item , mode , ...side && { side } , ...was && { was } , ...was_good && { was_good } } , at: ++Copy.clock , data: undefined , isKept: false };
		this.docs.set( item.uuid , doc );
		// What is deleted takes no ID from a doc that has it now.
		const holder = this.docs.get( this.ids.get( item.id ) );
		if ( !holder || holder === doc || !item.deleted && !item.expired && !item.lost || this.isGone( holder ) ) this.ids.set( item.id , item.uuid );
		if ( item.sealed ) this.hasSealed = true;
		return doc;
	}

	// wasSealed says whether the last that this browser knows of a doc was end-to-end.
	wasSealed( { uuid } ) {
		const known = this.docs.get( uuid )?.item;
		return Boolean( known?.sealed || known?.was_signed );
	}

	// take checks items that were asked for at a time and keeps them. `takesPlain` says
	// whether docs that the host can read belong here. What else came along proves
	// who changed some of them.
	async take( { items , ...given } , asked , takesPlain ) {
		items = items.map( ( item ) => Copy.givenOf( item ) );
		// Of one whose time is over nothing can be left but that.
		items = items.filter( ( item ) => !item.expired || item.sealed || takesPlain && !this.wasSealed( item ) || this.end( item , asked ) );
		// Somebody else shares it from before the collection became end-to-end. It comes once a
		// browser of theirs has sealed it.
		items = items.filter( ( item ) => takesPlain || item.sealed || !item.list || item.owner === this.account || this.docs.has( item.uuid ) );
		// One that the host could read was deleted before it could not any more. Leaving it out would
		// say the same.
		const wasPlain = ( item ) => !this.wasSealed( item );
		items = items.filter( ( item ) => takesPlain || item.sealed || !item.deleted || this.docs.has( item.uuid ) );
		const proofs = this.proofsOf( given );
		// Whoever manages a doc can let the host read it, and everybody who has it says for
		// themself whether they go along.
		const isOpened = ( item ) => !item.sealed && takesPlain && this.wasSealed( item );
		if ( items.some( ( item ) => isOpened( item ) && !this.isLate( item , asked ) ) ) await this.allow();
		await this.openLists( items );
		const [ unsure , ended ] = [ new Set() , new Set() ];
		await Promise.all( items.map( async ( item ) => {
			if ( this.isSame( item ) || this.isLate( item , asked ) ) return;
			const isRight = item.sealed ? await this.isSigned( item , proofs ) : takesPlain && "data" in item || item.deleted === true && ( takesPlain || wasPlain( item ) ) || takesPlain && item.expired === true;
			if ( isRight || this.isLate( item , asked ) ) return;
			// Nobody signs a doc again that is gone, or whose time is over.
			if ( !item.deleted && !item.expired && !this.isOver( item ) || !item.sealed?.right || !await this.isSigned( item , proofs , true ) ) throw this.bad( item.id );
			( item.deleted ? unsure : ended ).add( item.uuid );
		}));
		if ( items.some( ( { list } ) => list ) ) await this.lists.openMerged();
		const allowed = new Map();
		for ( const { uuid , sealed } of items ) if ( sealed?.permit ) allowed.set( uuid , ( await proofs.permit( sealed.permit ) )?.may( this.placeOf( {} ) ).change.get( uuid )?.[ 0 ] ?? 0 );
		// The key with which an account signed the list that a change by an API key counts by, or with which
		// it confirmed that one.
		const numbers = new Map();
		for ( const { uuid , sealed , deleted } of items ) {
			if ( deleted && sealed?.confirmed ) numbers.set( uuid , sealed.confirmed.key_number );
			else if ( sealed?.right ) numbers.set( uuid , ( await proofs.right( sealed.right ) )?.number ?? 0 );
		}
		await this.checkOlder( items , numbers );
		for ( const { change , can , ...item } of items ) {
			const [ found , uuid ] = [ this.docs.get( item.uuid ) , this.ids.get( item.id ) ];
			const lost = found?.item.lost ? found.item : null;
			if ( lost && !this.isAfterLost( item , lost , numbers.get( item.uuid ) ?? item.sealed?.key_number ) ) throw this.bad( item.id );
			const known = lost ? undefined : found;
			if ( this.isSame( item ) && item.list && item.owner !== found.item.owner ) this.put( { ...found.item , owner: item.owner } );
			if ( this.isSame( item ) && item.side && !found.item.side ) this.put( { ...found.item , side: item.side } );
			if ( this.isSame( item ) || this.isLate( item , asked ) ) continue;
			// A key that was stopped deleted it, and its account did not confirm that. A doc that this browser
			// knows stays as it was.
			if ( unsure.has( item.uuid ) && known?.item.sealed && !known.item.deleted ) {
				console.error( new Error( `A key that was stopped cannot delete ${item.id}.` ) );
				continue;
			}
			// The same if it changed the doc before its time was over. Only one that had an end is over then.
			if ( ended.has( item.uuid ) && known?.item.sealed && !known.item.deleted && known.item.revision < item.revision ) {
				if ( known.item.delete_at || this.deleteAfter ) this.put( { ...known.item , revision: item.revision , expired: true } );
				else console.error( new Error( `A key that was stopped cannot end ${item.id}.` ) );
				continue;
			}
			const isOther = uuid && uuid !== item.uuid && !item.deleted && !item.expired && this.isReplaced( item );
			if ( isOther || known && known.item.id !== item.id ) throw this.bad( item.id );
			if ( known?.item.sealed && !item.sealed && !( isOpened( item ) && item.revision > known.item.revision ) ) throw this.bad( item.id );
			// Nobody writes with an older key again, except a device that was removed.
			if ( known?.item.sealed && item.sealed && item.revision > known.item.revision && this.signedBy( item ) === this.signedBy( known.item ) && ( numbers.get( item.uuid ) ?? item.sealed.key_number ) < this.leastOf( known ) ) throw this.bad( item.id );
			if ( item.sealed && item.revision > ( known?.item.revision ?? 0 ) && !this.mayFollow( item , known ) ) throw this.bad( item.id );
			// This tab can have changed the doc during the check.
			if ( item.sealed?.permit && this.isPassed( item , allowed.get( item.uuid ) ) ) throw this.bad( item.id );
			if ( known && ( item.revision < known.item.revision || item.revision === known.item.revision && item.sealed && !this.isNews( item ) && !this.isReturned( item , known.item ) ) ) throw this.bad( item.id );
			const good = item.sealed && this.goodOf( item , known );
			// An API key goes on with what was sealed for it until a browser seals the newest.
			const least = lost?.by === this.signedBy( item ) ? lost.least : item.sealed?.right && known?.item.sealed && this.signedBy( item ) === this.signedBy( known.item ) && this.leastOf( known );
			this.put( { ...item , ...item.expired && this.hadNoEnd( item ) , ...good && { good } , ...unsure.has( item.uuid ) && { is_unsure: true } , ...least && { least } } );
		}
	}

	// checkOlder looks for changes of known docs with an older key than the newest one of the account. The
	// host takes none of those once there is a newer key. So if this browser heard of that key before it
	// last had every change, a device that was removed made them. What an API key or a lambda does goes by
	// what was signed before, until a browser of that account signs it again, so there it asks.
	async checkOlder( items , numbers ) {
		const late = new Map();
		for ( const item of items ) {
			const known = this.docs.get( item.uuid )?.item;
			if ( !item.sealed || known && item.revision <= known.revision ) continue;
			// Of what others shared only now, nobody can tell when they wrote it.
			const was = this.docs.get( this.ids.get( item.id ) )?.item;
			if ( known ? !known.sealed && !known.was_signed : item.list && !was?.was_signed && this.signedBy( item ) !== this.account ) continue;
			// Nobody saw it before the account that it is from was merged into this one.
			if ( !known && !item.list && this.signedBy( item ) !== this.account ) continue;
			const syncedAt = known?.lost ? Copy.timeOf( known.synced_at ) : !known && item.list && was ? Copy.timeOf( was.synced_at ) : this.syncedAt;
			const by = this.signedBy( item );
			const heard = await Trust.heardOf( by );
			const number = numbers.get( item.uuid ) ?? item.sealed.key_number;
			if ( !heard || number >= heard.number || heard.at >= syncedAt ) continue;
			const isDirect = !item.sealed.permit && !item.sealed.lambda && ( !item.sealed.right || item.deleted && Boolean( item.sealed.confirmed ) );
			// It can be back in a group in which it wrote something long ago.
			const isBack = !known && item.list && !was?.was_signed;
			if ( isDirect && !isBack ) throw this.bad( item.id );
			late.set( `${by} ${heard.number}${isBack ? " back" : ""}` , { by , id: item.id , isBack } );
		}
		for ( const [ place , { by , id , isBack } ] of late ) if ( !await Sharing.olderIsRight( { ask: this.ask , me: this.account } , place , by , isBack ) ) throw this.bad( id );
	}

	static givenOf( item ) {
		return Object.fromEntries( this.GIVEN.filter( ( name ) => Object.hasOwn( item , name ) ).map( ( name ) => [ name , item[ name ] ] ) );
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
	leastOf( { item } ) {
		return Copy.leastOf( item );
	}

	static leastOf( { least = 0 , sealed } ) {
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
			permit: once( ( id ) => this.readPermit( permits[ id ] , id ) ),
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
		if ( !item.list ) return !before?.list || this.isReturned( item , before );
		if ( !before ) return true;
		if ( before.list?.id === item.list.id ) return item.list.number >= before.list.number && !( item.deleted && this.lists.had( item.list.id , item.list.number , by ).can === "add" );
		// Only its owner puts a doc under a list, and whoever manages that takes it to another one.
		return this.isSameOne( by , before.owner ) || Boolean( before.list && this.lists.had( before.list.id , before.list.number , by )?.manages );
	}

	// isReturned says whether a doc was signed again for the account that it came from, because the merge
	// of that one is taken apart. Only its own key can do that.
	isReturned( item , before ) {
		const by = this.signedBy( item );
		return !item.list && !item.deleted === !before.deleted && by !== this.account && this.signedBy( before ) !== by && this.isMine( by );
	}

	// isSameOne says whether an account is another one, or stands for it since a merge.
	isSameOne( account , other ) {
		return account === other || Trust.behind( this.account , account , true ).some( ( one ) => one.account === other );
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

	// placeOf gives where a state was signed: here, or where the doc was before it was carried.
	placeOf( item ) {
		return { id: item.id , ...item.sealed?.signed_in ?? { instance: this.instance , collection: this.id , account: this.signedBy( item ) } };
	}

	// wasThere says whether the account that signed a state in another place is the one that has it
	// here, and gets the keys of that place.
	async wasThere( item ) {
		if ( !item.sealed.signed_in ) return true;
		const { account } = item.sealed.signed_in;
		if ( account !== this.signedBy( item ) ) {
			const found = ( await Trust.of( this.account , this.ask , [ account ] ) ).get( account );
			const isSame = found.same?.has( this.signedBy( item ) ) || Boolean( item.list ) && await this.isSamePerson( found , this.signedBy( item ) );
			if ( !isSame ) return false;
		}
		if ( !item.list && account !== this.account && !this.keysThere.has( account ) ) this.keysThere.set( account , await Keys.of( account ) );
		return true;
	}

	// isSamePerson says whether another account belongs to the person of one that was looked up. Somebody
	// who came along with a group has one in each place, and its lists say what each could do there. It is
	// not enough for a doc that is under no list: only a signed text says where that one went.
	async isSamePerson( one , account ) {
		const other = ( await Trust.of( this.account , this.ask , [ account ] ) ).get( account );
		const isKnown = ( { state } ) => ![ "none" , "changed" ].includes( state );
		return isKnown( one ) && isKnown( other ) && Trust.whose( one ) === Trust.whose( other );
	}

	// fields are what a doc's signature is about.
	fields( item , { action , key_number , files_keys = "" } , key , body ) {
		const { uuid , revision , deleted = false , list } = item;
		const { instance , collection , account , id } = this.placeOf( item );
		return [ instance , collection , uuid , account , ...list ? [ list.id , list.number , list.secret ] : [] , revision , deleted , action , key_number , key , body , Crypt.fromBase64( files_keys ) , id ];
	}

	// statement is what the signature of a doc's last change is about, with its label.
	statement( item ) {
		const { sealed } = item;
		return [ item.list ? "doc.shared" : "doc.change" , this.fields( item , sealed , Crypt.fromBase64( sealed.key ) , Crypt.fromBase64( sealed.body ) ) ];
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
	async readPermit( { text , signature , key_number } , id ) {
		if ( Crypt.shortHash( text ) !== id ) return null;
		const permit = JSON.parse( text );
		const signer = await this.signKeyOf( permit.account , key_number );
		if ( !signer || !await Crypt.check( signer , "lambda.permit" , [ text ] , Crypt.fromBase64( signature ) ) ) return null;
		const may = ( { instance , collection } ) => {
			const { change = {} , create = false } = permit.instance === instance && permit.collections[ collection ] || {};
			return { change: new Map( Object.entries( change ) ) , create };
		};
		return { account: permit.account , action: permit.action , key_number , sign: Crypt.fromBase64( permit.sign ) , may };
	}

	// signerOf gives the public key that has to have signed a doc's last change: the
	// account's, or that of a lambda or an API key which was allowed to make it.
	async signerOf( item , proofs , isOld ) {
		const { uuid , sealed } = item;
		const at = this.placeOf( item );
		// The owner has to have picked that the host can open the doc. Then a lambda needs nothing
		// from a device.
		if ( sealed.lambda ) return await Picks.takes( this , item , isOld ) ? Crypt.fromBase64( sealed.lambda ) : null;
		if ( sealed.right ) {
			const found = await proofs.right( sealed.right );
			// What a key changed that was stopped is signed again by its account. Only old states of docs
			// are left as they were.
			if ( !found || found.right.account !== at.account ) return null;
			const may = Right.may( found.right , at.collection );
			// A lambda that can only add made the doc in the call that it names, and nothing after that.
			const isAdded = () => item.revision === 1 && !item.list && !item.deleted && Crypt.madeDoc( sealed.action , at.collection , at.id ) === uuid;
			const isRight = may === "change" ? isOld || found.isNow : may === "add" && isAdded() && ( isOld || found.isNow );
			return isRight ? Crypt.fromBase64( found.right.sign ) : null;
		}
		if ( !sealed.permit ) return this.signKeyOf( at.account , sealed.key_number );
		const permit = await proofs.permit( sealed.permit );
		// A lambda gets keys as new as the permit at most. With an older permit, it is from a
		// device that was removed.
		if ( !permit || permit.account !== at.account || permit.action !== sealed.action || permit.key_number < sealed.key_number ) return null;
		// A lambda leaves the key of a doc as it is, and does not get to know another one. So
		// nobody who was not there during the call can use the permit for it later.
		const { change , create } = permit.may( at );
		const [ from , key_hash ] = change.get( uuid ) ?? [];
		if ( from ? Crypt.shortHash( sealed.key ) !== key_hash : !create || Crypt.madeDoc( permit.action , at.collection , at.id ) !== uuid ) return null;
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
			// A browser signs the newest state again, so only an old one is from another place.
			if ( item.sealed.signed_in && !isOld || !await this.wasThere( item ) ) return false;
			if ( !this.isUnder( item ) ) {
				// A merge that this tab has not heard of yet can be the reason.
				await ( item.list ? Trust.again( this.account , this.ask , this.placeOf( item ).account ) : this.openAgain() );
				if ( !this.isUnder( item ) ) return false;
			}
			// The account of a key that was stopped signs again that the key deleted something.
			const { signature , key_number } = item.deleted && sealed.confirmed || sealed;
			const signer = await ( item.deleted && sealed.confirmed ? this.signKeyOf( this.placeOf( item ).account , key_number ) : this.signerOf( item , proofs , isOld ) );
			return Boolean( signer ) && await Crypt.check( signer , ...this.statement( item ) , Crypt.fromBase64( signature ) );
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
		if ( !list ) return item.owner === this.account && this.isMine( this.signedBy( item ) );
		const version = this.lists.lists.get( list.id )?.versions[ list.number - 1 ]?.list;
		const right = version && this.lists.had( list.id , list.number , this.placeOf( item ).account );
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
		item = { ...Copy.givenOf( item ) , deleted: false };
		if ( item.sealed ) await this.openLists( [ item ] );
		if ( item.sealed && !await this.isSigned( item , proofs , true ) ) throw this.bad( item.id );
		return this.read( item );
	}

	// isDoubtful says whether an earlier state or a note can be from somebody who may not change the doc any
	// more, and who made it only now: an API key that was stopped, a device that was removed, or somebody who
	// has less than they had. Nobody signs when something was made.
	async isDoubtful( item , proofs ) {
		const { uuid , list , sealed: { right , permit , lambda , key_number , signed_in: there } } = item;
		if ( right && ( await proofs.right( right ) )?.isNow !== true ) return true;
		const by = this.signedBy( item );
		if ( !list && by !== this.account ) return right || lambda || !permit && key_number < ( this.keysThere.get( by )?.newest ?? Infinity );
		if ( by !== this.account ) return this.lists.rights( ( this.docs.get( uuid )?.item.list ?? list ).id , by )?.can !== "change";
		if ( right || lambda ) return false;
		return ( permit ? ( await proofs.permit( permit ) )?.key_number ?? 0 : key_number ) < ( this.keysThere.get( there?.account ) ?? this.keys ).newest;
	}

	// openLast is for the state that a doc had right before it was deleted, or when its time was over. The
	// host could give an older one, and that would come back as the newest.
	async openLast( uuid , item , proofs ) {
		const known = this.docs.get( uuid )?.item;
		const [ revision , signature ] = known?.deleted ? [ known.revision - 1 , known.was ] : [ known?.expired ? known.revision : null , known?.sealed?.signature ];
		if ( item.uuid !== uuid || item.revision !== revision || signature && item.sealed?.signature !== signature ) throw this.bad( known?.id ?? uuid );
		const data = await this.openOld( item , proofs );
		// What somebody did who may only add, and did more than that, does not come back either.
		const good = known.deleted ? known.was && known.was_good : known.good;
		return good ? this.read( good ) : data;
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

	keyOf( { uuid , sealed , list , by } ) {
		const there = sealed.signed_in;
		const collection = there?.collection ?? this.id;
		if ( list ) return Crypt.open( this.lists.forCollection( list.id , list.secret , collection ) , "doc.key.list" , [ collection , uuid , list.id , list.secret ] , Crypt.fromBase64( sealed.key ) );
		const { all } = this.keysThere.get( there?.account ?? by ) ?? this.keys;
		const key = all.get( sealed.key_number );
		const [ fields , wrapped ] = [ [ collection , uuid , sealed.key_number ] , Crypt.fromBase64( sealed.key ) ];
		// Only a lambda seals a key to the public half.
		if ( wrapped[ 0 ] === Crypt.HYBRID ) return Crypt.openBox( Keys.boxOf( key ) , "doc.key.account" , fields , wrapped );
		return Crypt.open( Keys.forCollection( key , collection ) , "doc.key.account" , fields , wrapped );
	}

	// filesKeysOf gives the keys that files of a doc were attached with, the oldest first, and
	// last the one for new files. That one follows from the doc's own key. So what is attached
	// after a device gave the doc a new one does not open with anything from before.
	filesKeysOf( { id , uuid , sealed , list , by } ) {
		try {
			const key = this.keyOf( { uuid , sealed , list , by } );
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

	// openNotes checks and opens what the host kept about changes of a doc, the last one first. Each says
	// in `isDoubtful` whether somebody can have made it only now.
	async openNotes( { id , uuid , revision , sealed: now , by: nowBy , list: nowList } , notes , proofs ) {
		await this.openLists( notes.map( ( { list } ) => ( { list , sealed: true } ) ) );
		return Promise.all( notes.map( async ( { action , key , key_number , permit , lambda , right , note , signature , list , by , signed_in , ...rest } , at ) => {
			try {
				if ( !( rest.revision <= revision ) || at > 0 && !( rest.revision < notes[ at - 1 ].revision ) ) throw new CannotOpen();
				// The doc itself says who made its last change.
				// One from another place has the key that the doc had there.
				const isLast = action === now?.action && ( signed_in || right === now.right && key === now.key && key_number === now.key_number && ( by ?? this.account ) === ( nowBy ?? this.account ) && list?.id === nowList?.id && list?.number === nowList?.number );
				if ( now && rest.revision === revision && !isLast ) throw new CannotOpen();
				const sealed = { action , key , key_number , permit , lambda , right , signed_in };
				const item = { id , uuid , revision: rest.revision , sealed , list , by , owner: this.account };
				const signer = await this.wasThere( item ) && this.isUnder( item ) && await this.signerOf( item , proofs , true );
				const bytes = Crypt.fromBase64( note );
				if ( !signer || !await Crypt.check( signer , list ? "doc.shared-undo" : "doc.undo" , this.noteFields( item , rest.revision , bytes ) , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
				const opened = Crypt.open( this.keyOf( item ) , "doc.undo" , [ uuid , rest.revision , action ] , bytes );
				const text = Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( opened ) );
				// Somebody who may only add did what they may.
				const isAdded = () => this.lists.rights( ( nowList ?? list ).id , item.by )?.can === "add" && text.changes.every( ( { kind } ) => kind === "added" );
				return { ...text , revision: rest.revision , isDoubtful: await this.isDoubtful( item , proofs ) && !( this.signedBy( item ) !== this.account && isAdded() ) };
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
		const { instance , collection , account } = this.placeOf( item );
		return [ instance , collection , uuid , account , revision , action , key_number , Crypt.hash( null , note ) , ...list ? [ list.id , list.number ] : [] ];
	}

	// seal makes the next state of a doc, or a new one with that ID. It gives the item as the
	// host will have it, and in `note` how the change is taken back. `about` has the name of the
	// doc and the changes, or is null in a collection where nothing is. `to` is a list that it
	// goes to. Without one, it stays under the one that it has.
	// `had` are the keys of the files of a doc that the host could read until now.
	// `made` is the UUID of a new one.
	async seal( before , id , data , deleted , { action_id: action , label } , about , to = before?.list?.id , had = null , made = Transport.newId() ) {
		const { newest , all } = this.keys;
		const [ uuid , revision ] = before ? [ before.uuid , before.revision + 1 ] : [ made , 1 ];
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
		const right = this.lists.rights( id );
		if ( !right ) throw new HostError( 404 , { code: "not_found" , message: "There is no such doc." , source: "host" } );
		if ( right.can === "read" ) throw new HostError( 403 , { code: "read_only" , message: "You can only read here." , source: "host" } );
		if ( !this.lists.isProven( id ) ) {
			await Sharing.proven( { lists: this.lists , ask: this.ask , me: this.account } , id );
			return this.under( id );
		}
		if ( right.manages ) await Sharing.fresh( { lists: this.lists , ask: this.ask , me: this.account } , id );
		const { number , secret } = this.lists.newest( id );
		return { id , number , secret: secret.number };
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
		const began = Date.now();
		let part;
		do {
			const asked = ++Copy.clock;
			part = await ask( "docs.changes" , { after: this.position } );
			// It would go on for ever.
			if ( part.more && part.next === this.position ) throw this.bad( "" );
			// The account stands for another one now, or does not any more.
			if ( part.anew ) {
				await this.openMerged( true );
				await this.forget( [ ...new Set( [ ...this.docs.values() ].map( ( { item } ) => !item.lost && item.list?.id ).filter( Boolean ) ) ].map( ( list ) => ( { list } ) ) );
			}
			await this.forget( part.lost );
			await this.lists.load( this.ask , part.lists.filter( ( { id } ) => this.lists.newest( id ) ) );
			await this.take( part , asked , takesPlain );
			this.position = part.next;
		} while ( part.more );
		this.syncedAt = began;
		this.save();
	}

	// forget takes away what the account cannot read any more. The host cannot say that of a doc
	// that nobody else has.
	async forget( lost ) {
		for ( const { list , uuid } of lost ) {
			if ( list ) {
				// Whoever is on the newest version of it still has its docs.
				if ( this.lists.newest( list ) ) await this.lists.load( this.ask , [ { id: list } ] , true );
				if ( !this.lists.rights( list ) ) this.loseList( list );
				continue;
			}
			const known = this.docs.get( uuid )?.item;
			if ( known && !known.lost && !known.list && !await this.isApart( known ) ) throw this.bad( known.id );
			if ( known && !known.lost ) this.lose( known );
		}
	}

	// isApart says whether a doc came from an account that was merged into this one, if that was taken apart
	// since.
	async isApart( item ) {
		const from = item.side ?? this.signedBy( item );
		const isBehind = ( isEver ) => Trust.behind( this.account , this.account , isEver ).some( ( { account } ) => account === from );
		if ( !isBehind( false ) && isBehind( true ) ) return true;
		await this.openMerged( true );
		return !isBehind( false ) && isBehind( true );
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
			const head = { position: this.position , mode_number: this.modeNumber , mode_sure: this.modeSure , mode_sign: this.modeSign , synced_at: this.syncedAt , epoch: this.epoch };
			const docs = [ ...this.docs.values() ];
			if ( this.isOff ) {
				// Which revisions there were still says when the host gives an older one.
				const left = docs.filter( ( { item } ) => item.sealed || item.lost ).map( ( { item } ) => ( { item: this.lostOf( item ) , isKept: false } ) );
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
