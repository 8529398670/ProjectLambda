// Making one person of two, for somebody who is there twice, and two again. The owner signs what is to
// happen. Then a browser of the one who goes gives the keys of their accounts, or the owner's browser if
// it can open those, and the next browser of the one who stays takes them in. The host passes all of it
// on and can open none of it, so each of them checks what the one before did. See src/carry/union.rs.
const Union = {
	// How many people there are to pick from.
	MOST: 500,

	// of is the card on the page of somebody, for the owner. That one goes, and the other one stays.
	async of( one ) {
		const { items } = await Transport.send( "everyone.list" , { sort: "name" , limit: this.MOST } );
		// Each one goes by an account that they have. Whoever has none cannot be merged.
		const others = items.filter( ( { person , is_owner , is_service , places } ) => person !== one.person && !is_owner && !is_service && places.length > 0 );
		if ( one.is_owner || one.is_service || one.instance.is_test || others.length === 0 ) return null;
		const into = Build.select( others.map( ( { name , places } ) => [ places[ 0 ].account , `${name} · ${places.map( ( { instance } ) => instance?.name ).filter( Boolean ).join( ", " )}` ] ) , others[ 0 ].places[ 0 ].account );
		return InstanceList.form( Text.get( "union.heading" ) , Text.get( "merge.look" ) , async () => {
			await Called.sure( null , [ one.id , into.value ] );
			await Manage.enter( () => this.preview( { from: one.id , into: into.value } ) );
		} , Build.line( Text.get( "union.help" , { name: one.name } ) , "mb-3" ) , Build.field( Text.get( "union.into" ) , into ) );
	},

	// preview says what would happen, with what clashes and what is picked for it. Nothing has changed yet.
	async preview( wanted ) {
		const body = Build.make( "div" );
		const show = async () => {
			const plan = await Transport.send( "unions.plan" , wanted );
			if ( !plan.from.accounts.includes( wanted.from ) || !plan.into.accounts.includes( wanted.into ) ) throw Firsts.bad( "The host gave the preview of another merge." );
			body.replaceChildren( this.outcome( wanted , plan , show ) );
			return plan;
		};
		const { from , into } = await show();
		return [ Text.get( "merge.title" , { name: from.name , into: into.name } ) , body ];
	},

	outcome( wanted , plan , show ) {
		const { from , into , both , alone } = plan;
		const names = { name: from.name , into: into.name };
		const field = ( label , places , now , set ) => {
			const pick = Build.select( places , now );
			pick.addEventListener( "change" , () => Screen.busy( pick , () => { set( pick.value ); return show(); } ) );
			return Build.field( label , pick );
		};
		const sum = ( name ) => both.reduce( ( all , one ) => all + one[ name ] , 0 );
		const lines = [
			Text.get( "union.takes" , names ),
			alone.length > 0 && Text.get( "union.alone" , { ...names , instances: Sharing.join( alone ) } ),
			...both.map( ( one ) => Text.get( "union.both" , { ...names , instance: one.instance , count: one.docs } ) ),
			Text.get( "union.sign_in" , names ),
			both.length > 0 && Text.get( "merge.stops" , names ),
			sum( "schedules" ) > 0 && Text.get( "carry.schedules" , { count: sum( "schedules" ) } ),
			Text.get( "union.stricter" ),
			Text.get( plan.asks ? "union.asks" : "union.silent" , names ),
			Text.get( "merge.back" ),
		];
		const roles = both.filter( ( one ) => new Set( one.roles ).size > 1 ).map( ( one ) => field( Text.get( "union.role" , { instance: one.instance } ) , [ ...new Set( one.roles ) ].map( ( role ) => [ role , PeopleList.roleName( role ) ] ) , one.role , ( role ) => { wanted.roles = { ...wanted.roles , [ one.from ]: role }; } ) );
		const start = Build.button( Text.get( "merge.start" ) , async () => {
			await Owner.open();
			await Carry.begin( () => this.start( wanted , plan ) );
			Manage.leave( Text.get( plan.asks ? "union.asked" : "union.started" , names ) );
		} , "btn-primary" );
		return Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ),
			...roles,
			sum( "lists" ) > 0 && field( Text.get( "merge.rights" , { count: sum( "lists" ) } ) , [ [ "less" , Text.get( "merge.less" ) ] , [ "more" , Text.get( "merge.more" ) ] ] , plan.takes_more ? "more" : "less" , ( pick ) => { wanted.takes_more = pick === "more"; } ),
			Build.buttons( start ),
		);
	},

	// start signs what the owner wants. Whose the accounts are comes from what each of them signed, and
	// not from the host.
	async start( wanted , plan ) {
		const firsts = await this.sure( plan );
		await this.stricter( plan );
		const went = await this.signed( plan.went , "person" , plan.from.id , plan.into.id , { from: firsts[ 0 ] , to: firsts[ 1 ] } );
		const both = [];
		for ( const { from , into , went: texts } of plan.both ) both.push( { from , went: [ await this.signed( texts , "account" , from , into ) ] } );
		const { id } = await Transport.send( "unions.start" , { ...wanted , preview: plan.preview , went: [ went ] , both } );
		// The rest waits for somebody else, or is done here at once.
		if ( !plan.asks ) await this.give( await this.look( id ) );
	},

	// sure gives the hash of the first key of both, once the owner knows that they are who the host says.
	async sure( { from , into } ) {
		const { items } = await Transport.send( "accounts.list" );
		const own = items.find( ( { is_over } ) => !is_over );
		const { me , ask } = await Sharing.open( await Page.openAccount( own.id ) );
		const known = await Trust.of( me , ask , [ ...from.accounts , ...into.accounts ] );
		const firsts = [];
		for ( const { id , name , accounts , first } of [ from , into ] ) {
			const all = accounts.map( ( account ) => known.get( account ) );
			const changed = accounts.find( ( account ) => [ "none" , "changed" ].includes( known.get( account ).state ) );
			if ( changed ) throw Trust.changed( me , changed );
			if ( all.some( ( one ) => one.person !== id || one.isOwner || one.first !== first ) ) throw Firsts.bad( "The keys of an account are not those of the person whom the host names." );
			if ( all.some( ( { state } ) => state === "new" ) ) {
				if ( !await Ask.show( Text.get( "sharing.unchecked_heading" ) , Text.get( "union.unchecked" , { name } ) , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) ) ) throw Sharing.saidNo();
				for ( const one of all ) Trust.accept( one );
			}
			firsts.push( first );
		}
		return firsts;
	},

	// stricter signs another pick if the one who goes has a stricter one somewhere, so that nothing of
	// theirs can be opened by more than before.
	async stricter( { from , into } ) {
		const last = ( await Security.all( await Transport.send( "security.read" ) ) ).at( -1 );
		if ( !last ) return;
		const { host , instances , people } = last.pick;
		const places = [ ...new Set( [ ...from.instances , ...into.instances ] ) ];
		const wanted = {};
		for ( const [ name , values ] of Object.entries( Pick.DETAILS ) ) {
			const [ goes , stays ] = [ from , into ].map( ( { id } ) => places.map( ( place ) => values.indexOf( Pick.counts( last.pick , place , id )[ name ] ) ) );
			if ( stays.some( ( value , at ) => value > goes[ at ] ) ) wanted[ name ] = values[ Math.min( ...goes , ...stays ) ];
		}
		if ( Object.keys( wanted ).length === 0 ) return;
		const own = people.find( ( { id } ) => id === into.id );
		const all = [ ...people.filter( ( one ) => one !== own ) , { id: into.id , ...own , ...wanted } ];
		await Transport.send( "security.save" , await Picks.write( { host , instances , people: all } , last , Owner.version.list.key_number , Owner.secret ) );
	},

	// signed is the next text about where somebody or something is, signed by the owner. The accounts sign
	// it later.
	async signed( texts , kind , from , to , keys ) {
		const chain = Went.read( texts , kind ).get( from ) ?? [];
		if ( await Went.isOlder( from , chain ) ) throw new CannotOpen();
		const before = chain.at( -1 );
		const text = JSON.stringify( { kind , from , to , number: ( before?.number ?? 0 ) + 1 , previous: before?.hash ?? null , ...keys && { keys } } );
		const { key } = await Owner.signer( Owner.secret );
		return { text , signatures: [ { key_number: Owner.version.list.key_number , signature: Crypt.base64( await Crypt.sign( key , "merged.into" , [ text ] ) ) } ] };
	},

	// keepUp does what waits for whoever is here. Only one tab does it.
	async keepUp() {
		if ( Shell.main || !Owner.isOpen ) return;
		await navigator.locks.request( "lambda-unions" , { ifAvailable: true } , async ( lock ) => {
			if ( !lock ) return;
			const { items } = await Transport.send( "unions.list" );
			const works = { asked: ( look ) => this.give( look ) , given: ( look ) => this.take( look ) , parting: ( look ) => this.part( look ) };
			for ( const { id , stage , is_mine: isMine } of items ) {
				if ( !isMine || !Object.hasOwn( works , stage ) ) continue;
				// One that does not work keeps no other from it.
				try { await works[ stage ]( await this.look( id ) ); } catch ( error ) { console.error( error ); }
			}
		});
	},

	async look( id ) {
		const look = await Transport.send( "unions.look" , { id } );
		if ( look.id !== id ) throw Firsts.bad( "The host gave another merge." );
		return look;
	},

	// check gives the keys of both from their first one on, if the newest key of the owner signed that
	// they are to be one. `name` is the text that says it.
	async check( look , name = "went" ) {
		const [ from , into ] = await Promise.all( [ Trust.chain( look.from_texts , look.from ) , Trust.chain( look.into_texts , look.into ) ] );
		const owners = await Trust.ownerChain( look.owner_texts , Trust.rootOf( Owner.version.list ) );
		const isBack = name === "back";
		const keys = await this.one( look[ name ] , "person" , look.from , isBack ? look.from : look.into , owners );
		if ( from.length === 0 || into.length === 0 || keys?.from !== from[ 0 ].hash || keys.to !== ( isBack ? from : into )[ 0 ].hash ) throw new CannotOpen();
		return { from , into , owners };
	},

	// one gives the keys that a text names, if it says exactly this and the newest key of the owner signed it.
	async one( went , kind , from , to , owners ) {
		const text = JSON.parse( went.text );
		if ( text.kind !== kind || text.from !== from || text.to !== to || !await Went.isByOwner( went , owners.slice( -1 ) ) ) throw new CannotOpen();
		return text.keys;
	},

	// isOwn says whether the newest of these keys is the one of this browser.
	isOwn( chain ) {
		return chain.at( -1 ).sign === Owner.version.list.sign;
	},

	// ask gives whether somebody says yes. One that was closed is asked again the next time.
	async ask( id , ...lines ) {
		const isYes = await Ask.show( Text.get( "union.ask_heading" ) , lines.filter( Boolean ).join( " " ) , Text.get( "union.ask_yes" ) , Text.get( "ask.no" ) );
		if ( isYes === false ) await Transport.send( "unions.refuse" , { id } );
		return isYes === true;
	},

	// give seals the keys of every account of the one who goes, for the one who stays.
	async give( look ) {
		const { id , from , accounts , to , to_public , both , went , asks , name , into_name } = look;
		await Owner.catchUp();
		const { from: own , into: theirs , owners } = await this.check( look );
		const isMine = Owner.version.list.person === from;
		if ( isMine && !this.isOwn( own ) ) throw new CannotOpen();
		const last = theirs.at( -1 );
		const box = ( await Trust.keysOf( to , [ to_public ] , [ last ] ) ).get( last.number )?.box;
		if ( !box ) throw new CannotOpen();
		for ( const one of both ) await this.one( one.went , "account" , one.from , one.into , owners );
		if ( isMine && !await this.ask( id , Text.get( "union.ask_from" , { name , into: into_name } ) , asks && Text.get( "union.ask_way_back" ) ) ) return;
		const keys = isMine ? new Map( await Promise.all( accounts.map( async ( account ) => [ account , await Keys.of( account ) ] ) ) ) : await this.recovered( look , own.at( -1 ) );
		if ( accounts.some( ( account ) => !keys.has( account ) ) || both.some( ( one ) => !accounts.includes( one.from ) ) ) throw new CannotOpen();
		await Transport.send( "unions.give" , {
			id,
			signatures: await Promise.all( accounts.map( ( account ) => this.signature( account , keys.get( account ) , went.text ) ) ),
			both: await Promise.all( both.map( ( one ) => this.signature( one.from , keys.get( one.from ) , one.went.text ) ) ),
			keys: await Promise.all( accounts.map( ( account ) => this.sealed( id , account , keys.get( account ) , { number: last.number , box: Crypt.fromBase64( box ) } ) ) ),
		});
	},

	// recovered gives the keys of somebody whom the owner can bring back.
	async recovered( { from , wrap , sealed } , last ) {
		const secret = OwnerKey.unwrap( Owner.secret , from , wrap );
		try {
			if ( Crypt.base64( ( await Owner.signer( secret ) ).publicKey ) !== last.sign ) throw new CannotOpen();
			return await Keys.make( secret , sealed , last.number );
		} finally {
			Crypt.wipe( secret );
		}
	},

	async signature( account , { newest , all } , text ) {
		return { account , key_number: newest , signature: Crypt.base64( await Crypt.sign( all.get( newest ).signer , "merged.into" , [ text ] ) ) };
	},

	// sealed has the keys of one account from after a number on, which only the other one's key opens, and
	// the signature of the account.
	async sealed( id , account , { newest , all } , { number: to , box } , after = 0 ) {
		const keys = [ ...all ].filter( ( [ number ] ) => number > after ).map( ( [ number , { own } ] ) => ( { number , key: Crypt.base64( Crypt.sealBox( box , "merge.key" , [ id , account , number ] , own ) ) } ) );
		const text = JSON.stringify( keys );
		const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "merge.yes" , [ id , Crypt.fromBase64( Crypt.hashText( text ) ) ] ) );
		return { account , text , to , key_number: newest , signature };
	},

	// opened gives the keys that the other one sealed: { id , number , own }. `last` is the newest key of
	// that one, which signed the newest key of each account. `pairOf` gives what opens them.
	async opened( { id , items } , last , pairOf , went = null ) {
		const found = [];
		for ( const { account , text , to , key_number: number , signature , public: one } of items ) {
			const sign = ( await Trust.keysOf( account , [ one ] , [ last ] ) ).get( number )?.sign;
			const isRight = sign && await Crypt.check( Crypt.fromBase64( sign ) , "merge.yes" , [ id , Crypt.fromBase64( Crypt.hashText( text ) ) ] , Crypt.fromBase64( signature ) );
			const by = went?.signatures.find( ( by ) => by.account === account );
			if ( !isRight || went && ( by?.key_number !== number || !await Went.isBy( sign , went.text , by ) ) ) throw new CannotOpen();
			const keys = JSON.parse( text ).map( ( one ) => ( { id: account , number: one.number , own: Crypt.openBox( pairOf( account , to ) , "merge.key" , [ id , account , one.number ] , Crypt.fromBase64( one.key ) ) } ) );
			const newest = keys.find( ( one ) => one.number === number );
			if ( !newest || Math.max( ...keys.map( ( one ) => one.number ) ) !== number ) throw new CannotOpen();
			const { publicKey } = await Crypt.signer( Crypt.subkey( newest.own , "account.sign" ) );
			if ( Crypt.base64( publicKey ) !== sign ) throw new CannotOpen();
			found.push( ...keys );
		}
		return found;
	},

	// take makes the accounts those of whoever is here, with a new key of their own.
	async take( look ) {
		const { id , to , accounts , given , went , both , asks , name , into_name , instances } = look;
		await Owner.catchUp();
		const { from: theirs , into: own } = await this.check( look );
		if ( !this.isOwn( own ) || given.id !== id ) throw new CannotOpen();
		if ( asks && !await this.ask( id , Text.get( "union.ask_into" , { name , into: into_name } ) ) ) return;
		const { all } = await Keys.of( to );
		const taken = await this.opened( given , theirs.at( -1 ) , ( _ , number ) => Keys.boxOf( all.get( number ) ) , went );
		if ( accounts.some( ( account ) => !taken.some( ( one ) => one.id === account ) ) ) throw new CannotOpen();
		await Owner.renew( () => false , [] , true , { taken , instances , into: new Map( both.map( ( one ) => [ one.from , one.into ] ) ) , send: ( change ) => Transport.send( "unions.take" , { id , change } ) } );
		await Owner.catchUp();
		// Another tab can show the home screen without what came.
		if ( !Page.current ) await Shell.open();
	},

	// returned opens what somebody gets back whose accounts were with another person for a while.
	async returned( { returned , owner_texts , accounts } ) {
		if ( !returned ) return [];
		const { list } = Owner.version;
		const owners = await Trust.ownerChain( owner_texts , Trust.rootOf( list ) );
		const theirs = await Trust.chain( returned.texts , returned.person );
		const { text } = returned.went;
		const { kind , from , to , keys } = JSON.parse( text );
		const isRight = kind === "person" && from === list.person && to === returned.person && keys.to === theirs[ 0 ]?.hash;
		if ( !isRight || !await Went.isByOwner( returned.went , owners ) ) throw new CannotOpen();
		const own = await Keys.make( Owner.secret , accounts , list.key_number );
		return this.opened( returned , theirs.at( -1 ) , ( account , number ) => Keys.boxOf( own.get( account ).all.get( number ) ) );
	},

	// part gives the accounts back. Each of them gets its docs first, and then the keys go to whoever had
	// them before.
	async part( look ) {
		const { id , accounts , both , went , back } = look;
		const { owners , into: own } = await this.check( look , "back" );
		if ( !this.isOwn( own ) ) throw new CannotOpen();
		for ( const one of both.filter( ( { is_apart } ) => !is_apart ) ) {
			await this.one( one.back , "account" , one.from , one.from , owners );
			await Merge.end( { id: one.merge , into: one.into } , async () => ( { text: one.back.text , signatures: [ ...one.back.signatures.filter( ( { account } ) => account === undefined ) , await this.signature( one.from , await Keys.of( one.from ) , one.back.text ) ] } ) );
		}
		await Owner.catchUp();
		const [ signatures , keys ] = [ [] , [] ];
		for ( const account of accounts ) {
			const found = await Keys.of( account );
			// The newest key that they have themselves is the one that signed it then.
			const by = went.signatures.find( ( one ) => one.account === account );
			const before = found.all.get( by?.key_number );
			if ( !before || !await Went.isBy( Crypt.base64( before.sign ) , went.text , by ) ) throw new CannotOpen();
			signatures.push( await this.signature( account , found , back.text ) );
			keys.push( await this.sealed( id , account , found , { number: by.key_number , box: Keys.boxOf( before ).publicKey } , by.key_number ) );
		}
		await Transport.send( "unions.return" , { id , signatures , keys } );
		await Owner.catchUp();
		if ( !Page.current ) await Shell.open();
	},

	// all is the card of those that go on or can be taken apart, for the owner.
	async all() {
		const { items } = await Transport.send( "unions.list" );
		if ( items.length === 0 ) return null;
		return Build.card( Text.get( "union.unions" ) , Build.rows( items.map( ( { id , stage , name , into_name , at , until , asks } ) => {
			const names = { name , into: into_name };
			const canEnd = [ "asked" , "given" ].includes( stage );
			return Build.row( {
				icon: "people",
				name: Text.get( "merge.one" , names ),
				details: [ Merge.day( at ) , stage === "done" ? Text.get( "merge.until" , { day: Merge.day( until ) } ) : Text.get( `union.is_${stage}` , stage === "asked" && !asks ? { name: Text.get( "union.your_browser" ) } : names ) ],
				buttons: [
					stage === "done" && Devices.button( Text.get( "merge.apart" ) , () => Manage.enter( () => this.previewApart( id ) ) ),
					canEnd && Devices.button( Text.get( "union.stop" ) , async () => {
						await Transport.send( "unions.refuse" , { id } );
						Manage.leave( Text.get( "union.stopped" ) );
					}),
				],
			});
		}) , "" ) );
	},

	// previewApart says what goes back, and which docs others lose by that.
	async previewApart( id ) {
		const plan = await Transport.send( "unions.plan" , { apart: id } );
		const names = { name: plan.name , into: plan.into_name };
		const shared = plan.both.flatMap( ( one ) => one.shared ).map( ( { collection , name } ) => Build.row( { icon: "collection" , name: name ?? Text.get( "history.something" ) , details: [ collection ] } ) );
		const lines = [
			Text.get( "union.goes_back" , names ),
			Text.get( "merge.stays" , names ),
			Text.get( "merge.stopped" ),
			Text.get( plan.recovers ? "union.back_link" : "union.back_own" , names ),
			Text.get( "union.parts" , names ),
			shared.length > 0 && Text.get( "merge.shared" , names ),
		];
		const apart = Build.button( Text.get( "merge.apart" ) , async () => {
			await Owner.open();
			await Carry.begin( () => this.apart( plan ) );
			Manage.leave( Text.get( "union.parting" , names ) );
		} , "btn-primary" );
		return [ Text.get( "merge.apart_title" , names ) , Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , shared.length > 0 && Build.rows( shared , "" ) , Build.buttons( apart ) ) ];
	},

	// apart signs that they are two people again, with the same first key as before.
	async apart( { id , from , went: texts , both } ) {
		const { keys } = Went.read( texts , "person" ).get( from )?.at( -1 ) ?? {};
		if ( !keys ) throw new CannotOpen();
		const went = await this.signed( texts , "person" , from , from , { from: keys.from , to: keys.from } );
		const parts = [];
		for ( const one of both ) parts.push( { from: one.from , went: [ await this.signed( one.went , "account" , one.from , one.from ) ] } );
		await Transport.send( "unions.part" , { id , went: [ went ] , both: parts } );
	},
};
