// The keys of this browser, and the host they are for. They are made when someone
// signs in and saved where only this address can use them. No script can read a
// private one, not even this one.
const Device = {
	// make prepares keys for a new session, and gives what the host is told. It saves
	// them first, so a browser that cannot do that does not use up a link.
	async make() {
		const { box , sign , saved } = await Crypt.newDevice();
		await this.change( ( store ) => store.put( saved , "next" ) );
		return { box: Crypt.base64( box ) , sign: Crypt.base64( sign ) , name: this.name() };
	},

	// keep makes the prepared keys the ones of this browser. A host is unproved until its
	// list of the owner's devices was checked, unless a link said which one it is.
	async keep( host , isProved = true ) {
		const saved = await this.read( "next" );
		await this.change( ( store ) => {
			store.put( isProved ? { ...saved , host } : { ...saved , host , unproved: true } , "current" );
			store.delete( "next" );
		} );
	},

	// remember keeps the newest list of the owner's devices that this browser has seen,
	// so that no older one is believed.
	async remember( { number , hash } ) {
		const saved = await this.read();
		// Another tab may have signed out, or have seen a newer one.
		if ( !saved || saved.list?.number > number ) return;
		delete saved.unproved;
		await this.change( ( store ) => store.put( { ...saved , list: { number , hash } } , "current" ) );
	},

	// forgetUnproved is for a browser that closed before it had checked the host.
	async forgetUnproved() {
		if ( ( await this.read() )?.unproved ) await this.forget();
	},

	// read gives what is saved, or nothing. It asks each time, because another tab may
	// have signed in or out.
	async read( name = "current" ) {
		let found;
		await this.change( ( store ) => { found = store.get( name ); } );
		return found.result;
	},

	async forget() {
		await this.change( ( store ) => store.clear() );
	},

	// change does something with the saved keys, and is done once it is on the disk.
	async change( work ) {
		const database = await new Promise( ( resolve , reject ) => {
			const opening = indexedDB.open( "lambda" );
			opening.onupgradeneeded = () => opening.result.createObjectStore( "device" );
			opening.onsuccess = () => resolve( opening.result );
			opening.onerror = () => reject( opening.error );
		} );
		try {
			await new Promise( ( resolve , reject ) => {
				const change = database.transaction( "device" , "readwrite" );
				change.oncomplete = resolve;
				change.onabort = () => reject( change.error );
				work( change.objectStore( "device" ) );
			} );
		} finally {
			database.close();
		}
	},

	// name is how the owner will know this browser, such as "Safari on iPhone".
	name( agent = navigator.userAgent , touches = navigator.maxTouchPoints ) {
		const find = ( names ) => names.find( ( [ pattern ] ) => pattern.test( agent ) )?.[ 1 ];
		// Most of them also name the ones they want to be taken for, so the order counts.
		const browser = find( [
			[ /Edg/ , "Edge" ],
			[ /OPR\// , "Opera" ],
			[ /SamsungBrowser/ , "Samsung Internet" ],
			[ /Firefox|FxiOS/ , "Firefox" ],
			[ /Chrome|CriOS/ , "Chrome" ],
			[ /Safari/ , "Safari" ],
		] );
		let system = find( [
			[ /iPhone/ , "iPhone" ],
			[ /iPad/ , "iPad" ],
			[ /Android/ , "Android" ],
			[ /Macintosh/ , "Mac" ],
			[ /Windows/ , "Windows" ],
			[ /CrOS/ , "ChromeOS" ],
			[ /Linux/ , "Linux" ],
		] );
		// An iPad says it is a Mac, but no Mac has a touch screen.
		if ( system === "Mac" && touches > 1 ) system = "iPad";
		if ( !browser || !system ) return browser ?? system ?? Text.get( "device.unknown" );
		return Text.get( "device.name" , { browser , system } );
	},
};
