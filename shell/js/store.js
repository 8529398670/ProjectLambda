// The docs that this browser keeps, so that it does not have to ask for all of them each
// time. Each is sealed as the host has it, and once more with a key of this browser. All
// of it only saves time: without room for it everything still works.
const Store = {
	NAME: "lambda-docs",

	// read gives what is kept of a collection: how far it goes, and its docs. It is null if
	// there is nothing that this browser can open.
	async read( collection ) {
		try {
			const lock = ( await Device.read() )?.lock;
			if ( !lock ) return null;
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

	// write saves docs, and gives whether it did. Each is { item , isKept }. One that is kept
	// already is only written if it is gone, because another tab signed in again. Another tab
	// can also have saved a newer one, which stays. Nothing goes away again, because what is
	// kept is also how this browser knows an old doc that the host gives as a new one.
	async write( collection , head , docs ) {
		try {
			return await navigator.locks.request( this.NAME , async () => {
				// It may have been signed out since.
				const lock = ( await Device.read() )?.lock;
				if ( !lock ) return false;
				const old = await this.one( lock , [ collection , "" ] );
				const names = [ "mode_number" , "mode_sure" ];
				const next = Object.fromEntries( names.map( ( name ) => [ name , Math.max( head[ name ] , old?.[ name ] ?? 0 ) ] ) );
				// If another tab got further, its docs are here too, and a few come twice.
				next.position = head.position;
				if ( head.has_sealed ) next.has_sealed = true;
				let places;
				await this.change( ( records ) => { places = records.getAllKeys( this.all( collection ) ); } );
				const there = new Set( old ? places.result.map( ( [ , doc ] ) => doc ) : [] );
				const items = docs.filter( ( { item , isKept } ) => !isKept || !there.has( item.uuid ) ).map( ( { item } ) => item );
				const isNewer = await Promise.all( items.map( async ( item ) => !there.has( item.uuid ) || !( ( await this.one( lock , [ collection , item.uuid ] ) )?.revision > item.revision ) ) );
				const newer = items.filter( ( _ , at ) => isNewer[ at ] );
				const records = [ [ "" , next ] , ...newer.map( ( item ) => [ item.uuid , item ] ) ].map( ( [ doc , value ] ) => [ [ collection , doc ] , value ] );
				const sealed = await Promise.all( records.map( async ( [ place , value ] ) => [ place , await this.seal( lock , place , value ) ] ) );
				await this.change( ( records ) => {
					// It is from an earlier session, and nobody can open it.
					if ( !old ) records.delete( this.all( collection ) );
					for ( const [ place , value ] of sealed ) records.put( value , place );
				} );
				return true;
			} );
		} catch ( error ) {
			this.tell( error );
			return false;
		}
	},

	// kept gives one thing that this browser remembers besides docs, such as a person whom it has
	// seen, or null.
	async kept( kind , id ) {
		try {
			const lock = ( await Device.read() )?.lock;
			return lock ? await this.one( lock , [ kind , id ] ) : null;
		} catch ( error ) {
			this.tell( error );
			return null;
		}
	},

	// keep remembers something like that. Nobody waits for it.
	async keep( kind , id , value ) {
		try {
			await navigator.locks.request( this.NAME , async () => {
				const lock = ( await Device.read() )?.lock;
				if ( !lock ) return;
				const sealed = await this.seal( lock , [ kind , id ] , value );
				await this.change( ( records ) => records.put( sealed , [ kind , id ] ) );
			} );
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
		} );
		try {
			await new Promise( ( resolve , reject ) => {
				const change = database.transaction( "records" , "readwrite" );
				change.oncomplete = resolve;
				change.onabort = () => reject( change.error );
				work( change.objectStore( "records" ) );
			} );
		} finally {
			database.close();
		}
	},
};
