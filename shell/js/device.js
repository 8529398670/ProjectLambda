// The keys of this browser, and the host they are for. They are made when someone
// signs in and saved where only this address can use them. No script can read a
// private one, not even this one.
const Device = {
	// Whether other people use this browser, as it said when it was read last. Then nothing is kept.
	isShared: false,

	// What the person ticked when they signed in. A browser that signs in again is what it was before.
	wantsShared: null,

	// make prepares keys for a new session, and gives what the host is told. It saves
	// them first, so a browser that cannot do that does not use up a link.
	async make() {
		const { box , sign , saved } = await Crypt.newDevice();
		const shared = this.wantsShared ?? this.isShared;
		await this.change( ( store ) => store.put( { ...saved , ...shared && { shared } } , "next" ) );
		return { box: Crypt.base64( box ) , sign: Crypt.base64( sign ) , name: this.name() , ...shared && { shared } };
	},

	// keep makes the prepared keys the ones of this browser. A host is unproved until its
	// list of the owner's devices was checked, unless a link said which one it is. One that
	// `isTaken` was never proved, because a password or a simple passkey cannot do that. It is taken
	// for the right one until a link or a list says more.
	async keep( host , isProved = true , isTaken = false ) {
		const [ saved , old ] = [ await this.read( "next" ) , await this.read() ];
		// It was signed in to the same host before.
		const knew = Boolean( old?.host ) && Crypt.base64( old.host ) === Crypt.base64( host );
		await this.change( ( store ) => {
			store.put( { ...saved , host , ...knew && { knew , restored: old.restored } , ...!isProved && { unproved: true } , ...isTaken && { taken: true } } , "current" );
			store.delete( "next" );
		});
	},

	// keepAt makes keys the ones of this browser at an app's own address. `site` says which
	// host and app they are for, where the host's own address is, and whether the browser
	// came with a pass or a link.
	// Another tab may be away for a pass, and its keys stay.
	async keepAt( saved , site ) {
		await this.change( ( store ) => {
			store.delete( "next" );
			const reading = store.get( "current" );
			reading.onsuccess = () => {
				const old = reading.result;
				// What it has seen of this host still counts.
				const isSame = old?.list && old.app === site.app && Crypt.base64( old.host ) === Crypt.base64( site.host );
				store.put( { ...saved , ...site , ...isSame && { list: old.list } , at: Date.now() } , "current" );
			};
		});
	},

	// preparePass makes the keys for a session at an app's address, and a pair that the
	// pass for it is sealed to. They wait here, with the view that was open.
	async preparePass( view ) {
		// A new pass for the same browser leaves the docs that it kept.
		const { box , sign , saved } = await Crypt.newDevice( ( await this.read() )?.lock );
		const [ seed , state ] = [ Crypt.random( 32 ) , Crypt.base64( Crypt.random( 32 ) ) ];
		const pair = Crypt.boxPair( seed );
		const device = { box: Crypt.base64( box ) , sign: Crypt.base64( sign ) , name: this.name() };
		const waiting = { saved , device , view , state , at: Date.now() , seed: await Crypt.sealHere( saved.lock , "pass" , seed ) };
		Crypt.wipe( seed , pair.privateKey );
		// Each tab waits for its own.
		await this.change( ( store ) => store.put( waiting , `pass/${state}` ) );
		return { box: Crypt.base64( pair.publicKey ) , sign: device.sign , state };
	},

	// passOf opens a sealed pass, if this browser asked for it in the last while. It is
	// null for any other. What waited for it is gone after that.
	async passOf( sealed , app , lasts ) {
		let all;
		await this.change( ( store ) => { all = store.getAll( IDBKeyRange.bound( "pass/" , "pass0" ) ); } );
		const isOld = ( { at } ) => Math.abs( Date.now() - at ) > lasts;
		let found = null;
		for ( const waiting of all.result.filter( ( one ) => !isOld( one ) ) ) {
			try {
				const pair = Crypt.boxPair( await Crypt.openHere( waiting.saved.lock , "pass" , waiting.seed ) );
				const inside = JSON.parse( new TextDecoder().decode( Crypt.openBox( pair , "app.pass" , [ app , location.origin ] , Crypt.fromBase64( sealed ) ) ) );
				Crypt.wipe( pair.privateKey );
				if ( inside.state === waiting.state ) found = { ...inside , ...waiting };
			} catch {
				// It is for another tab, or nobody here asked for it.
			}
		}
		const done = all.result.filter( ( one ) => isOld( one ) || one.state === found?.state );
		await this.change( ( store ) => { for ( const { state } of done ) store.delete( `pass/${state}` ); } );
		return found;
	},

	// remember keeps the newest list of the owner's devices that this browser has seen,
	// so that no older one is believed.
	async remember( { number , hash } ) {
		await this.change( ( store ) => {
			// All in one step, because another tab may sign out or see a newer one.
			const reading = store.get( "current" );
			reading.onsuccess = () => {
				const saved = reading.result;
				if ( !saved || saved.list?.number > number ) return;
				delete saved.unproved;
				delete saved.taken;
				store.put( { ...saved , list: { number , hash } } , "current" );
			};
		});
	},

	// allow asks once after the host was put back from a backup, if this browser knew it before.
	// Then a doc can be older than the person remembers, and nobody but the owner should have done
	// that. It gives whether to go on. An older list of the owner's devices is never taken.
	allow( { id , at , moment } ) {
		return navigator.locks.request( "lambda-restored" , async () => {
			const saved = await this.read();
			if ( !saved || saved.restored === id ) return true;
			const text = Text.get( "restored.text" , { at: Build.time( at ) , moment: Build.time( moment ) } );
			if ( saved.knew && !await Ask.show( Text.get( "restored.heading" ) , text , Text.get( "restored.yes" ) , Text.get( "restored.no" ) ) ) return false;
			await this.accept( id );
			return true;
		});
	},

	// accept keeps that this person knows of a restore.
	async accept( restored ) {
		await this.change( ( store ) => {
			const reading = store.get( "current" );
			reading.onsuccess = () => { if ( reading.result ) store.put( { ...reading.result , restored } , "current" ); };
		});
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
		if ( name === "current" ) this.isShared = found.result?.shared === true;
		return found.result;
	},

	// forgetSession leaves the keys of other tabs that are away for a pass.
	async forgetSession() {
		await this.change( ( store ) => { for ( const name of [ "current" , "next" ] ) store.delete( name ); } );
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
		});
		try {
			await new Promise( ( resolve , reject ) => {
				const change = database.transaction( "device" , "readwrite" );
				change.oncomplete = resolve;
				change.onabort = () => reject( change.error );
				work( change.objectStore( "device" ) );
			});
		} finally {
			database.close();
		}
	},

	// name is how the owner will know this browser, such as "Safari on iPhone".
	name( agent = navigator.userAgent , touches = navigator.maxTouchPoints ) {
		const system = this.system( agent , touches );
		if ( this.isIcon() ) return system ? Text.get( "device.icon" , { system } ) : Text.get( "device.unknown" );
		// Most of them also name the ones they want to be taken for, so the order counts.
		const browser = this.find( agent , [
			[ /Edg/ , "Edge" ],
			[ /OPR\// , "Opera" ],
			[ /SamsungBrowser/ , "Samsung Internet" ],
			[ /Firefox|FxiOS/ , "Firefox" ],
			[ /Chrome|CriOS/ , "Chrome" ],
			[ /Safari/ , "Safari" ],
		]);
		if ( !browser || !system ) return browser ?? system ?? Text.get( "device.unknown" );
		return Text.get( "device.name" , { browser , system } );
	},

	// isIcon says whether this is the app behind an icon on a home screen.
	isIcon() {
		return navigator.standalone === true || Boolean( globalThis.matchMedia?.( "(display-mode: standalone)" ).matches );
	},

	find( agent , names ) {
		return names.find( ( [ pattern ] ) => pattern.test( agent ) )?.[ 1 ];
	},

	system( agent = navigator.userAgent , touches = navigator.maxTouchPoints ) {
		const system = this.find( agent , [
			[ /iPhone/ , "iPhone" ],
			[ /iPad/ , "iPad" ],
			[ /Android/ , "Android" ],
			[ /Macintosh/ , "Mac" ],
			[ /Windows/ , "Windows" ],
			[ /CrOS/ , "ChromeOS" ],
			[ /Linux/ , "Linux" ],
		]);
		// An iPad says it is a Mac, but no Mac has a touch screen.
		return system === "Mac" && touches > 1 ? "iPad" : system;
	},
};
