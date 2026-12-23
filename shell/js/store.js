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

	// write saves the docs that changed since the last time, whichever tab that was. `all`
	// starts over.
	async write( collection , head , docs , all ) {
		try {
			await navigator.locks.request( this.NAME , async () => {
				// It may have been signed out since.
				const lock = ( await Device.read() )?.lock;
				if ( !lock ) return;
				const old = all ? null : await this.head( lock , collection );
				if ( old && old.position >= head.position && old.mode_number >= head.mode_number ) return;
				const next = { position: Math.max( head.position , old?.position ?? 0 ) , mode_number: Math.max( head.mode_number , old?.mode_number ?? 0 ) };
				const newer = docs.filter( ( { change } ) => !old || change > old.position );
				const records = [ [ "" , next ] , ...newer.map( ( doc ) => [ doc.item.uuid , doc ] ) ].map( ( [ doc , value ] ) => [ [ collection , doc ] , value ] );
				const sealed = await Promise.all( records.map( async ( [ place , value ] ) => [ place , await this.seal( lock , place , value ) ] ) );
				await this.change( ( records ) => {
					if ( !old ) records.delete( this.all( collection ) );
					for ( const [ place , value ] of sealed ) records.put( value , place );
				} );
			} );
		} catch ( error ) {
			this.tell( error );
		}
	},

	async head( lock , collection ) {
		let found;
		await this.change( ( records ) => { found = records.get( [ collection , "" ] ); } );
		try {
			return found.result ? await this.open( lock , [ collection , "" ] , found.result ) : null;
		} catch {
			// It is from an earlier session.
			return null;
		}
	},

	// forget wipes everything. The keys of this browser have to be gone already, so that no
	// other tab writes again.
	async forget() {
		try {
			await navigator.locks.request( this.NAME , () => new Promise( ( resolve , reject ) => {
				const removing = indexedDB.deleteDatabase( this.NAME );
				removing.onsuccess = resolve;
				removing.onerror = () => reject( removing.error );
			} ) );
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
