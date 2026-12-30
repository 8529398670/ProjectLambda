// The docs that this browser keeps, so that it does not have to ask for all of them each
// time. Each is sealed as the host has it, and once more with a key of this browser. All
// of it only saves time: without room for it everything still works.
const Store = {
	NAME: "lambda-docs",
	// What is only here so that something opens faster, or without the host.
	COPIES: new Set( [ "answers" , "files" , "pages" , "page_files" , "list_texts" ] ),
	// What still counts once the host was put back from a backup.
	LASTS: new Set( [ "called" , "devices" , "ended" , "places" , "removed" ] ),
	// The collections that this tab has used.
	used: new Set(),

	// read gives what is kept of a collection: how far it goes, and its docs. It is null if
	// there is nothing that this browser can open.
	async read( collection ) {
		try {
			const lock = await this.lock();
			if ( !lock ) return null;
			this.use( collection );
			let found;
			await this.change( ( records ) => { found = [ records.getAllKeys( this.all( collection ) ) , records.getAll( this.all( collection ) ) ]; } );
			const [ places , values ] = found.map( ( { result } ) => result );
			const opened = await Promise.all( values.map( ( value , at ) => this.open( lock , places[ at ] , value ) ) );
			// The head has the first place.
			return opened.length > 0 && places[ 0 ][ 1 ] === "" ? { head: opened[ 0 ] , docs: opened.slice( 1 ) } : null;
		} catch ( error ) {
			this.tell( error );
			return null;
		}
	},

	// write saves docs, and gives nothing if it did not. Each is { item , isKept }. One that is kept
	// already is only written if it is gone, because another tab signed in again. Another tab
	// can also have saved a newer one, which stays. Nothing goes away again, because what is
	// kept is also how this browser knows an old doc that the host gives as a new one.
	//
	// `head.epoch` is the one that the docs were read with. It gives the one that they have now.
	async write( collection , head , docs , epoch ) {
		try {
			return await navigator.locks.request( this.NAME , async () => {
				// It may have been signed out since.
				const lock = await this.lock();
				if ( !lock ) return false;
				const old = await this.one( lock , [ collection , "" ] );
				const names = [ "mode_number" , "mode_sure" ];
				const next = Object.fromEntries( names.map( ( name ) => [ name , Math.max( head[ name ] , old?.[ name ] ?? 0 ) ] ) );
				// If another tab got further, its docs are here too, and a few come twice.
				next.position = head.position;
				// A tab that the host tells nothing does not set it back. One from a clock that was ahead does not count.
				next.synced_at = Math.max( head.synced_at ?? 0 , old?.synced_at <= Date.now() ? old.synced_at : 0 );
				next.mode_sign = ( old && old.mode_number > head.mode_number ? old : head ).mode_sign ?? null;
				if ( head.has_sealed || old?.has_sealed ) next.has_sealed = true;
				// They were lost since they were read, so that all of them are written again.
				const isAgain = Boolean( old ) && old.epoch !== head.epoch;
				next.epoch = epoch ?? ( old ?? head ).epoch;
				if ( isAgain ) {
					this.used.delete( collection );
					this.use( collection );
				}
				let places;
				await this.change( ( records ) => { places = records.getAllKeys( this.all( collection ) ); } );
				const there = new Set( old ? places.result.map( ( [ , doc ] ) => doc ) : [] );
				const items = docs.filter( ( { item , isKept } ) => !isKept || isAgain || !there.has( item.uuid ) ).map( ( { item } ) => item );
				const isNewer = await Promise.all( items.map( async ( item ) => !there.has( item.uuid ) || !( ( await this.one( lock , [ collection , item.uuid ] ) )?.revision > item.revision ) ) );
				const newer = items.filter( ( _ , at ) => isNewer[ at ] );
				const records = [ [ "" , next ] , ...newer.map( ( item ) => [ item.uuid , item ] ) ].map( ( [ doc , value ] ) => [ [ collection , doc ] , value ] );
				const sealed = await Promise.all( records.map( async ( [ place , value ] ) => [ place , await this.seal( lock , place , value ) ] ) );
				await this.change( ( records ) => {
					// It is from an earlier session, and nobody can open it.
					if ( !old ) records.delete( this.all( collection ) );
					for ( const [ place , value ] of sealed ) records.put( value , place );
				});
				return { epoch: next.epoch };
			});
		} catch ( error ) {
			this.tell( error );
			return false;
		}
	},

	// kept gives one thing that this browser remembers besides docs, such as a person whom it has
	// seen, or null.
	async kept( kind , id ) {
		try {
			const lock = await this.lock();
			return lock ? await this.one( lock , [ kind , id ] ) : null;
		} catch ( error ) {
			this.tell( error );
			return null;
		}
	},

	// keep remembers something like that. Nobody waits for it.
	keep( kind , id , value ) {
		return this.keepAll( kind , [ [ id , value ] ] );
	},

	async keepAll( kind , values ) {
		if ( values.length === 0 ) return;
		try {
			await navigator.locks.request( this.NAME , async () => {
				const lock = await this.lock();
				if ( !lock ) return;
				const sealed = await Promise.all( values.map( async ( [ id , value ] ) => [ [ kind , id ] , await this.seal( lock , [ kind , id ] , value ) ] ) );
				await this.change( ( records ) => { for ( const [ place , value ] of sealed ) records.put( value , place ); } );
			});
		} catch ( error ) {
			this.tell( error );
		}
	},

	// lock gives the key of this browser. On a shared computer there is none, so nothing is kept.
	async lock() {
		const saved = await Device.read();
		return saved && !saved.shared ? saved.lock : null;
	},

	// use notes once for each tab when docs were used.
	use( place ) {
		if ( this.used.has( place ) ) return;
		this.used.add( place );
		this.keep( "uses" , place , { at: Date.now() } );
	},

	// names gives the IDs of one kind, and list what is kept for each too.
	async names( kind ) {
		let found;
		await this.change( ( records ) => { found = records.getAllKeys( this.all( kind ) ); } );
		return found.result.map( ( [ , id ] ) => id );
	},

	async list( kind ) {
		const found = await Promise.all( ( await this.names( kind ) ).map( async ( name ) => ( { name , value: await this.kept( kind , name ) } ) ) );
		return found.filter( ( { value } ) => value !== null );
	},

	// kinds gives every first part of a place, or those that start with something.
	async kinds( start = "" ) {
		let found;
		await this.change( ( records ) => { found = records.getAllKeys(); } );
		return [ ...new Set( found.result.map( ( [ kind ] ) => kind ) ) ].filter( ( kind ) => kind.startsWith( start ) );
	},

	// accountOf gives the account whose docs are at a place, or nothing if that has no docs.
	accountOf( place ) {
		return /^[\da-f-]{36} ([\da-f-]{36})( seen)?$/.exec( place )?.[ 1 ];
	},

	// sizes gives how many bytes there are of each kind.
	async sizes() {
		const sizes = new Map();
		await this.change( ( records ) => {
			const asked = records.openCursor();
			asked.onsuccess = () => {
				const at = asked.result;
				if ( !at ) return;
				sizes.set( at.key[ 0 ] , ( sizes.get( at.key[ 0 ] ) ?? 0 ) + at.value.length );
				at.continue();
			};
		});
		return sizes;
	},

	async drop( kind , id ) {
		await this.change( ( records ) => records.delete( [ kind , id ] ) );
	},

	async clear( kind ) {
		await this.change( ( records ) => records.delete( this.all( kind ) ) );
	},

	// lose leaves nothing of the docs of a collection, but which revisions this browser has seen and who
	// signed them.
	// Whoever has the docs still open finds another epoch, and writes them again.
	async lose( collection ) {
		const kept = await this.read( collection );
		if ( !kept ) return;
		const hasSealed = kept.head.has_sealed || kept.docs.some( ( { sealed } ) => sealed );
		const docs = kept.docs.map( ( item ) => ( item.deleted ? item : Copy.leftOf( item , this.accountOf( collection ) , Copy.timeOf( kept.head.synced_at ) ) ) );
		await this.write( collection , { ...kept.head , position: "" , has_sealed: hasSealed } , docs.map( ( item ) => ( { item , isKept: false } ) ) , Transport.newId() );
	},

	// Pieces of files are sealed with the key of the file, and stay as they are.
	async piece( file , number ) {
		let found;
		try { await this.change( ( records ) => { found = records.get( [ `pieces ${file}` , number ] ); } ); } catch ( error ) { this.tell( error ); }
		return found?.result ?? null;
	},

	async keepPiece( file , number , bytes ) {
		try {
			if ( await this.lock() ) await this.change( ( records ) => records.put( bytes.slice() , [ `pieces ${file}` , number ] ) );
		} catch ( error ) {
			this.tell( error );
		}
	},

	// one gives what is kept at a place, or null if there is nothing that opens.
	async one( lock , place ) {
		let found;
		await this.change( ( records ) => { found = records.get( place ); } );
		try {
			return found.result ? await this.open( lock , place , found.result ) : null;
		} catch {
			return null;
		}
	},

	// leave is for a session that ended. Nothing that somebody wrote stays, because the next one here can be
	// another person. What this browser knows of the host does, or the host could end a session to be believed again.
	async leave() {
		// The next person has to pick that for themself.
		Firsts.seen.delete( "tells_names here" );
		try {
			for ( const place of await this.kinds() ) {
				if ( this.COPIES.has( place ) || place === "tells_names" || place.startsWith( "pieces " ) || this.accountOf( place ) && place.endsWith( " seen" ) ) await this.clear( place );
				else if ( this.accountOf( place ) ) await this.lose( place );
			}
		} catch ( error ) {
			this.tell( error );
		}
	},

	// goBack is for a host that was put back, once the person said yes to that. Then most of it is older.
	async goBack() {
		for ( const place of await this.kinds() ) if ( !this.LASTS.has( place ) ) await this.clear( place );
	},

	// forget wipes everything. The keys of this browser have to be gone already, so that no
	// other tab writes again. The empty database stays: removing it can wait for many seconds in
	// Firefox, until it lets go of a page that was open before.
	async forget() {
		try {
			await navigator.locks.request( this.NAME , () => this.change( ( records ) => records.clear() ) );
		} catch ( error ) {
			this.tell( error );
		}
	},

	all( collection ) {
		return IDBKeyRange.bound( [ collection ] , [ collection , [] ] );
	},

	async seal( lock , place , value ) {
		return Crypt.sealHere( lock , place.join( "/" ) , Crypt.utf8( JSON.stringify( value ) ) );
	},

	async open( lock , place , sealed ) {
		return JSON.parse( new TextDecoder().decode( await Crypt.openHere( lock , place.join( "/" ) , sealed ) ) );
	},

	tell( error ) {
		console.warn( "This browser keeps no docs:" , error );
	},

	async change( work ) {
		const database = await new Promise( ( resolve , reject ) => {
			const opening = indexedDB.open( this.NAME );
			opening.onupgradeneeded = () => opening.result.createObjectStore( "records" );
			opening.onsuccess = () => resolve( opening.result );
			opening.onerror = () => reject( opening.error );
		});
		try {
			await new Promise( ( resolve , reject ) => {
				const change = database.transaction( "records" , "readwrite" );
				change.oncomplete = resolve;
				change.onabort = () => reject( change.error );
				work( change.objectStore( "records" ) );
			});
		} finally {
			database.close();
		}
	},
};
