// The keys of this browser, and the host they are for. They are made when someone
// signs in and saved where only this address can use them. No script can read a
// private one, not even this one.
const Device = {
	// Whether other people use this browser, as it said when it was read last. Then nothing is kept.
	isShared: false,

	// What the person ticked when they signed in. A browser that signs in again is what it was before.
	wantsShared: null,

	// Where the keys of this tab wait while it signs in. Another tab can sign in at the same moment.
	nextName: null,
	// How long they can wait there. After that the tab is gone.
	NEXT_LASTS: 86_400_000,

	// Which keys this tab works with, as { id , person }. Somebody else can sign in with another tab,
	// and what is open here is not theirs. The person is only there if a signed list says so.
	seen: null,
	// The ID of the person whom this tab shows, as the host says it.
	who: null,
	// Whether it shows something of a person at all, also if a kept page does not say whose. A visitor's does not.
	isOwn: false,
	// The ID of those that this tab signed in with itself.
	made: null,
	// How long to wait until the other tab knows who came, in milliseconds.
	WHO: 6000,

	// make prepares keys for a new session, and gives what the host is told. It saves
	// them first, so a browser that cannot do that does not use up a link.
	async make() {
		const shared = this.wantsShared ?? this.isShared;
		// The host can end a session whenever it likes. What this browser knows of it still opens after that.
		const { box , sign , saved } = await Crypt.newDevice( shared ? undefined : ( await this.last() )?.lock );
		const name = `next/${Crypt.base64( Crypt.random( 16 ) )}`;
		await this.change( ( store ) => {
			this.dropNext( store );
			store.put( { ...saved , ...shared && { shared } , made_at: Date.now() } , name );
			this.dropOld( store );
		});
		this.nextName = name;
		return { box: Crypt.base64( box ) , sign: Crypt.base64( sign ) , name: this.name() , ...shared && { shared } };
	},

	// keep makes the prepared keys the ones of this browser. A host is unproved until its
	// list of the owner's devices was checked, unless a link said which one it is. One that
	// `isTaken` was never proved, because a password or a simple passkey cannot do that. It is taken
	// for the right one until a link or a list says more.
	keep( ...how ) {
		// Two tabs that sign in do this one after the other.
		return navigator.locks.request( "lambda-keys" , () => this.keepAlone( ...how ) );
	},

	async keepAlone( host , isProved = true , isTaken = false ) {
		const [ next , old ] = [ await this.read( "next" ) , await this.last() ];
		// Another tab signed out in between.
		if ( !next ) throw this.gone();
		const id = Transport.newId();
		const { made_at , ...made } = next;
		// What the other tab locked has to open after this too.
		const saved = old?.lock && !old.shared && !made.shared ? await Crypt.relock( made , old.lock ) : made;
		// It was signed in to the same host before.
		const knew = Boolean( old?.host ) && Crypt.base64( old.host ) === Crypt.base64( host );
		// If this tab closes in between, nothing of the one before is there for the next one.
		if ( old ) await Store.leave();
		Object.assign( this , { made: id , who: null } );
		await this.change( ( store ) => {
			store.put( { ...saved , id , host , ...knew && { knew , restored: old.restored } , ...!isProved && { unproved: true } , ...isTaken && { taken: true } } , "current" );
			store.delete( "before" );
			this.dropNext( store );
		});
		this.nextName = null;
		if ( saved.shared || old && !knew && isProved ) await Store.forget(); else if ( old ) await Store.leave();
	},

	gone() {
		return new HostError( 412 , { code: "changed" , message: Text.get( "errors.changed" ) , source: "browser" } );
	},

	// Its name stays until that is saved, because a browser that is full takes all of it back.
	dropNext( store ) {
		if ( this.nextName ) store.delete( this.nextName );
	},

	// dropOld is for tabs that closed while they signed in.
	dropOld( store ) {
		const reading = store.openCursor( IDBKeyRange.bound( "next/" , "next0" ) );
		reading.onsuccess = () => {
			const at = reading.result;
			if ( !at ) return;
			if ( Math.abs( Date.now() - at.value.made_at ) > this.NEXT_LASTS ) at.delete();
			at.continue();
		};
	},

	// keepAt makes keys the ones of this browser at an app's own address. `site` says which
	// host and app they are for, where the host's own address is, and whether the browser
	// came with a pass or a link. `person` is who came, as the keys that came along say, if any did.
	// Another tab may be away for a pass, and its keys stay.
	keepAt( ...how ) {
		return navigator.locks.request( "lambda-keys" , () => this.keepAtAlone( ...how ) );
	},

	async keepAtAlone( made , site , person ) {
		if ( !made ) throw this.gone();
		const last = await this.last();
		// Another tab can have got in since these were made. What it locked has to open after this too.
		const saved = last?.lock && !last.shared && !made.shared && !site.shared ? await Crypt.relock( made , last.lock ) : made;
		const isHost = Boolean( last?.host ) && Crypt.base64( last.host ) === Crypt.base64( site.host );
		// Whoever has a link can have broken it, or made up what came along. So nothing of the one before is there
		// once these keys count, also if this tab closes in between.
		const isOther = Boolean( last ) && ( site.by === "link" || Boolean( last.list?.person ) && last.list.person !== person );
		if ( isOther ) await Store.leave();
		const id = Transport.newId();
		Object.assign( this , { made: id , who: null } );
		await this.change( ( store ) => {
			store.delete( "before" );
			this.dropNext( store );
			const reading = store.get( "current" );
			reading.onsuccess = () => {
				const old = reading.result;
				// What it has seen of this host still counts, if the same person is here again.
				const isSame = old?.list?.person && old.list.person === person && old.app === site.app && Crypt.base64( old.host ) === Crypt.base64( site.host );
				store.put( { ...saved , ...site , id , ...isHost && { knew: true , restored: last.restored } , ...isSame && { list: old.list } , at: Date.now() } , "current" );
			};
		});
		this.nextName = null;
		// Another tab can have saved something meanwhile.
		if ( site.shared || last && !isHost ) await Store.forget(); else if ( isOther ) await Store.leave();
	},

	// preparePass makes the keys for a session at an app's address, and a pair that the
	// pass for it is sealed to. They wait here, with the view that was open.
	async preparePass( view ) {
		// A new pass for the same browser leaves the docs that it kept.
		const { box , sign , saved } = await Crypt.newDevice( ( await this.last() )?.lock );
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

	// take keeps the list that came with a pass or a link for an app. Only that says who came, and
	// it can be somebody else than before.
	async take( { number , hash , person } ) {
		const before = ( await this.read() )?.list?.person;
		if ( before && before !== person ) await Store.leave();
		await this.remember( { number , hash , person , isNew: true } );
	},

	// remember keeps the newest list of the devices of whoever is here that this browser has seen,
	// so that no older one is believed.
	async remember( { number , hash , list , person = list && ( list.person ?? "owner" ) , isNew = false } ) {
		await this.change( ( store ) => {
			// All in one step, because another tab may sign out or see a newer one.
			const reading = store.get( "current" );
			reading.onsuccess = () => {
				const saved = reading.result;
				if ( !saved ) return;
				const old = saved.list;
				const isOther = Boolean( old?.person ) && old.person !== person;
				// A tab of somebody who was here before is late.
				if ( isOther ? !isNew : old?.number > number ) return;
				delete saved.unproved;
				delete saved.taken;
				store.put( { ...saved , list: { number , hash , person } } , "current" );
			};
		});
		// A browser that signs in again gets a new line on the list, and begins with what its link knows.
		if ( list && !( ( await this.newestList( list ) )?.number > number ) ) await Firsts.keep( "devices" , list.person ?? "owner" , { number , hash } );
	},

	// newestList gives the newest one of the same person that this browser has seen.
	newestList( { person } ) {
		return Firsts.of( "devices" , person ?? "owner" );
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
			if ( !saved.knew ) return true;
			// What it knew is newer than what the host has now, and this tab has some of it open.
			await Store.goBack();
			location.reload();
			return new Promise( () => {} );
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
		if ( ( await this.read() )?.unproved ) await this.forgetSession();
	},

	// read gives what is saved, or nothing. It asks each time, because another tab may
	// have signed in or out. If somebody else is here now, this tab begins anew.
	async read( name = "current" ) {
		const saved = await this.saved( name );
		return name === "current" && saved ? this.same( saved ) : saved;
	},

	async same( found ) {
		const { seen } = this;
		let saved = found;
		// A tab that shows nobody has nothing of anybody.
		if ( ( this.who || this.isOwn ) && seen && ![ seen.id , this.made ].includes( saved.id ) ) {
			for ( const end = Date.now() + this.WHO; saved && !saved.who && Date.now() < end; ) {
				await new Promise( ( resolve ) => { setTimeout( resolve , 100 ); } );
				saved = await this.saved( "current" );
			}
			if ( !saved ) return saved;
			const isOther = seen.person && saved.list?.person && saved.list.person !== seen.person;
			if ( isOther || saved.who !== this.who ) await this.anew();
		}
		this.seen = { id: saved.id , person: saved.list?.person ?? null };
		return saved;
	},

	// shows notes what this tab shows. Without the host that is whoever was here last.
	shows( person ) {
		this.who ??= person ?? null;
		this.isOwn = true;
	},

	// hear takes who the host says is signed in, and notes it with the keys for the other tabs.
	async hear( person ) {
		if ( !person ) return;
		if ( this.who && this.who !== person ) await this.anew();
		this.who = person;
		await this.change( ( store ) => {
			const reading = store.get( "current" );
			reading.onsuccess = () => {
				const saved = reading.result;
				if ( saved && !saved.who && this.seen && saved.id === this.seen.id ) store.put( { ...saved , who: person } , "current" );
			};
		});
	},

	// anew loads this tab again for whoever is signed in now.
	async anew() {
		location.reload();
		// The browser may have asked, and the person stayed. Nothing goes on here as somebody else.
		await new Promise( ( resolve ) => { setTimeout( resolve , this.WHO ); } );
		throw new HostError( 409 , { code: "other_account" , message: "Somebody else is signed in here now." , source: "browser" } );
	},

	async saved( name ) {
		const place = name === "next" ? this.nextName : name;
		if ( !place ) return undefined;
		let found;
		await this.change( ( store ) => { found = store.get( place ); } );
		// Without its keys nobody is signed in with it.
		const saved = name !== "current" || found.result?.signer ? found.result : undefined;
		if ( name === "current" ) this.isShared = saved?.shared === true;
		return saved;
	},

	// last gives what this browser is signed in with, or what it was before a session that ended.
	async last() {
		return await this.saved( "current" ) ?? await this.saved( "before" );
	},

	// forgetSession leaves the keys of other tabs that are away for a pass, and what opens the memory of this
	// browser once somebody signs in again.
	async forgetSession() {
		const last = await this.last();
		await this.change( ( store ) => {
			store.delete( "current" );
			this.dropNext( store );
			if ( last?.lock && !last.shared ) store.put( { lock: last.lock , host: last.host , restored: last.restored } , "before" );
		});
		this.nextName = null;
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
