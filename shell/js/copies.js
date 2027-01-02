// Copies of docs for somebody else. The browser of whoever has the docs seals them for the other
// account, and the browser of the other one saves them as its own, each with new keys. What is in
// them is never the host's to read, and the two need not be here at the same time.
const Copies = {
	HEADING: "copies.heading",
	isOwn: true,

	// How much goes into one sealed part, in letters. One doc alone can be more.
	PART: 500_000,
	// How many docs are read at once for it.
	AT_ONCE: 50,
	// How many IDs the preview names.
	NAMED: 20,

	// The doc that a page asked to copy, for the next look at the screen.
	wanted: null,
	// The offers that are being sealed in this tab, with what one is waiting for.
	running: new Map(),

	// openFor shows the screen for a page, which can name one doc.
	openFor( page , input ) {
		this.wanted = null;
		if ( ( input.id ?? null ) !== null ) {
			const collection = Docs.collection( page , input );
			const doc = Docs.copy( page , collection ).find( Docs.checkId( Docs.text( input , "id" ) , "id" ) );
			if ( !doc ) throw Docs.failure( 404 , "not_found" , "There is no such doc." );
			this.wanted = { account: page.me.id , kind: "doc" , collection: collection.id , doc: doc.item.uuid };
		}
		return Shell.visit( "/_host/copies" );
	},

	async show() {
		const [ { items: all } , { items: accounts } ] = await Promise.all( [ Transport.send( "copies.list" ) , Transport.send( "accounts.list" ) ] );
		const items = all.filter( ( one ) => !this.isForSelf( one ) );
		const own = accounts.filter( ( { is_over } ) => !is_over );
		const wanted = this.wanted;
		this.wanted = null;
		const [ takes , gives ] = [ items.filter( ( one ) => one.takes && one.state === "ready" ) , items.filter( ( one ) => !one.takes || one.gives ) ];
		return [
			Build.line( Text.get( "copies.body" ) , "mb-3" ),
			takes.length > 0 && Build.card( Text.get( "copies.for_you" ) , Build.rows( takes.map( ( one ) => this.taken( one ) ) , "" ) ),
			own.length > 0 && Build.card( Text.get( "copies.offer" ) , await this.form( own , wanted ) , wanted && Mirrors.button( wanted ) ),
			own.length > 0 && await Exports.person( own ),
			gives.length > 0 && Build.card( Text.get( "copies.given" ) , Build.rows( await Promise.all( gives.map( async ( one ) => this.given( one , await this.saidOf( one ) ) ) ) , "" ) ),
		];
	},

	sideOf( { name , instance } ) {
		return instance ? `${name} · ${instance.name}` : name;
	},

	nameOf( { name } ) {
		return name || Text.get( "copies.all" );
	},

	// Offering.

	// form is for the docs of one's own accounts.
	async form( own , wanted ) {
		const from = Build.select( own.map( ( { id , name , instance } ) => [ id , `${name} · ${instance.name}` ] ) , wanted?.account ?? own[ 0 ].id );
		const holder = Build.make( "div" );
		const draw = async () => {
			const account = from.value;
			const [ choices , people ] = await Promise.all( [ this.choices( account , wanted ) , this.people( account ) ] );
			if ( account === from.value ) holder.replaceChildren( this.pick( account , choices , people ) );
		};
		from.addEventListener( "change" , () => { draw().catch( ( error ) => Screen.explain( error ) ); } );
		await draw();
		return Build.make( "div" , "" , own.length > 1 && Build.field( Text.get( "copies.from" ) , from ) , holder );
	},

	// choices are what can go along: everything, one collection, one group, or the doc of a page.
	async choices( account , wanted ) {
		await Owner.open();
		const page = await Page.openAccount( account );
		const context = await Sharing.open( page );
		const { items: groups } = await context.ask( "groups.list" , {} );
		await Called.hear( page.instance.id , groups );
		const choices = [
			{ label: Text.get( "copies.all" ) , name: "" , what: { kind: "all" } },
			...page.collections.map( ( { id , name } ) => ( { label: Text.get( "copies.collection" , { name } ) , name , what: { kind: "collection" , collection: id } } ) ),
			...groups.filter( ( { is_everyone } ) => !is_everyone ).map( ( { id , name } ) => ( { label: Text.get( "copies.group" , { name } ) , name , what: { kind: "group" , group: id } } ) ),
		];
		if ( wanted?.account === account ) {
			const collection = page.collections.find( ( { id } ) => id === wanted.collection );
			const doc = ( await Docs.allOf( page , collection ) ).find( ( { item } ) => item.uuid === wanted.doc );
			const name = doc ? Fields.nameOf( Docs.copy( page , collection ).dataOf( doc ) , collection.name_field ) ?? "" : "";
			if ( doc ) choices.unshift( { label: Text.get( "copies.doc" , { name } ) , name: [ ...name ].slice( 0 , 100 ).join( "" ) , what: { kind: "doc" , collection: collection.id , doc: wanted.doc } } );
		}
		return choices;
	},

	async people( from ) {
		const { items } = await Transport.send( "copies.people" , { from } );
		for ( const [ instance , some ] of Map.groupBy( items , ( one ) => one.instance.id ) ) await Called.hear( instance , some );
		return items;
	},

	pick( from , choices , people ) {
		if ( people.length === 0 ) return Build.empty( Text.get( "copies.nobody" ) );
		const what = Build.select( choices.map( ( { label } , at ) => [ String( at ) , label ] ) , "0" );
		const to = this.receiver( people );
		const offer = Build.button( Text.get( "copies.send" ) , async () => {
			const choice = choices[ Number( what.value ) ];
			await this.offer( from , people.find( ( { id } ) => id === to.value ) , choice.what , choice.name );
			Manage.leave( Text.get( "copies.offered" ) );
		} , "btn-primary" );
		return Build.make( "div" , "" , Build.field( Text.get( "copies.what" ) , what ) , Build.field( Text.get( "copies.to" ) , to ) , Build.line( Text.get( "copies.help" ) ) , Build.buttons( offer ) );
	},

	receiver( people ) {
		return Build.select( people.map( ( one ) => [ one.id , this.sideOf( one ) ] ) , people[ 0 ].id );
	},

	async offer( from , to , what , name ) {
		await Called.sure( null , [ to.id ] );
		const page = await Page.openAccount( from );
		const only = page.collections.find( ( { id } ) => id === what.collection );
		await this.tellReads( to , only?.name );
		await this.trust( page , to );
		const { id } = await Transport.send( "copies.offer" , { from , to: to.id , what: JSON.stringify( what ) , name } );
		// The rest goes on by itself, also after the next start.
		this.begin( { id , from: { id: from } , to , what: JSON.stringify( what ) } );
	},

	// tellReads asks before anything goes where the host can read what it cannot read here. `only` is
	// the one collection that it is about.
	async tellReads( { reads } , only ) {
		const names = reads.filter( ( name ) => !only || name === only );
		if ( names.length === 0 ) return;
		if ( !await Ask.show( Text.get( "copies.reads_heading" ) , Text.get( "copies.reads" , { names: names.join( ", " ) } ) , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) ) ) throw Sharing.saidNo();
	},

	// card is for the page of somebody, whose docs the owner or an admin can have copied.
	async card( one ) {
		const people = await this.people( one.id );
		if ( people.length === 0 ) return null;
		const to = this.receiver( people );
		const offer = Build.button( Text.get( "copies.send" ) , async () => {
			await Called.sure( null , [ one.id , to.value ] );
			await this.tellReads( people.find( ( { id } ) => id === to.value ) );
			const what = JSON.stringify( { kind: "all" } );
			const { id , state } = await Transport.send( "copies.offer" , { from: one.id , to: to.value , what , name: "" } );
			// The owner needs no yes.
			if ( state === "sealing" ) await this.sign( { id , from: one , to: { id: to.value } , what } );
			Manage.leave( Text.get( "copies.asked" , { name: one.name } ) );
		});
		return Build.card( Text.get( "copies.of_person" ) , Build.line( Text.get( "copies.of_person_help" , { name: one.name } ) , "mb-3" ) , Build.field( Text.get( "copies.to" ) , to ) , Build.buttons( offer ) );
	},

	// duplicate invites somebody who starts out like one who is there.
	async duplicate( one ) {
		const { items } = await Transport.send( "accounts.list" );
		const own = items.find( ( { instance , is_over } ) => instance.id === one.instance.id && !is_over );
		if ( !own ) return null;
		const name = Object.assign( Build.input() , { maxLength: 80 } );
		const role = PeopleList.roles( one.own_role , one.role );
		const groups = PeopleList.groups( one.groups , one.groups.map( ( { id } ) => id ) );
		const like = { account: one.id , limits: true , docs: false };
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( Text.get( "copies.duplicate" ) , Text.get( "invites.make" ) , async () => {
			await Called.sure( null , [ one.id , ...groups.chosen() ] );
			const made = await Letting.invite( own.id , role.value , { groups: groups.chosen() , like , ...name.value.trim() && { name: name.value } } );
			holder.replaceChildren( Invites.result( made , "invites.link_one" ) );
		},
			Build.line( Text.get( "copies.duplicate_help" ) , "mb-3" ),
			Build.field( Text.get( "invites.name" ) , name ),
			Build.field( Text.get( "instances.role" ) , role ),
			groups.field( "invites.groups" ),
			Build.check( Text.get( "copies.with_limits" ) , true , ( isOn ) => { like.limits = isOn; } ),
			Build.check( Text.get( "copies.with_docs" ) , false , ( isOn ) => { like.docs = isOn; } ),
		));
		return holder;
	},

	// mirrors is the switch of one person, for the owner.
	mirrors( { id , mirrors } ) {
		return Build.card( Text.get( "copies.switch_heading" ) , Build.line( Text.get( "copies.switch_help" ) , "mb-3" ) , Build.check( Text.get( "copies.switch" ) , mirrors , ( isOn ) => {
			Transport.send( "copies.switch" , { account: id , is_on: isOn } ).then( () => Manage.tell( Text.get( "editor.saved" ) ) , ( error ) => Screen.explain( error ) );
		}));
	},

	// trust gives the keys of the other account once the person knows whose it is.
	async trust( page , { id , name } , wants = [] ) {
		const { me , ask } = await Sharing.open( page );
		const one = ( await Trust.of( me , ask , [ id ] , new Map( [ [ id , wants ] ] ) ) ).get( id );
		if ( one.state === "changed" ) throw Trust.changed( me , id );
		if ( one.state !== "new" ) return one;
		if ( !await Ask.show( Text.get( "sharing.unchecked_heading" ) , Text.get( "sharing.unchecked" , { names: name } ) , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) ) ) throw Sharing.saidNo();
		Trust.accept( one );
		return one;
	},

	// saidOf is what an offer that this person still has to agree to is about. The host could give it
	// any other name.
	async saidOf( one ) {
		if ( !one.gives || one.state === "ready" ) return this.nameOf( one );
		const what = this.read( one.what );
		const found = ( await this.choices( one.from.id , { account: one.from.id , ...what } ) ).find( ( choice ) => Object.entries( choice.what ).every( ( [ name , value ] ) => what[ name ] === value ) );
		return found?.label ?? null;
	},

	given( one , said ) {
		const details = [
			Text.get( "copies.way" , { from: this.sideOf( one.from ) , to: this.sideOf( one.to ) } ),
			Text.get( `copies.is_${one.state}` , { name: one.state === "ready" ? one.to.name : one.from.name } ),
			one.docs > 0 && Text.get( "copies.docs" , { count: one.docs } ),
			Text.get( "copies.ends" , { time: Build.time( one.ends_at ) } ),
		];
		// Its browser may still have to ask who the other one is.
		const agree = said !== null && one.gives && one.state !== "ready" && Build.button( Text.get( one.state === "asked" ? "copies.agree" : "copies.go_on" ) , async () => {
			const to = ( await this.people( one.from.id ) ).find( ( { id } ) => id === one.to.id );
			if ( to ) await this.tellReads( to );
			await this.trust( await Page.openAccount( one.from.id ) , one.to );
			if ( one.state === "asked" ) await Transport.send( "copies.agree" , { id: one.id } );
			this.begin( one );
			Manage.leave( Text.get( "copies.offered" ) );
		} , "btn-primary" );
		return Build.row( { icon: "copy" , name: said ?? Text.get( "history.something" ) , details , buttons: [ agree , this.refuse( one , one.gives && one.state === "asked" ? "copies.refuse" : "copies.take_back" ) ] } );
	},

	refuse( { id } , text ) {
		return Devices.button( text , async () => {
			await Transport.send( "copies.refuse" , { id } );
			Manage.leave( Text.get( "copies.gone" ) );
		});
	},

	// Sealing.

	// keepUp seals what was offered, as far as the other ones have keys.
	async keepUp() {
		if ( Shell.main || !Owner.isOpen ) return;
		const { items } = await Transport.send( "copies.list" );
		for ( const one of items ) {
			await this.follow( one ).catch( ( error ) => console.error( error ) );
			if ( one.gives && one.state === "sealing" ) await this.seal( one ).catch( ( error ) => console.error( error ) );
		}
		await this.keepOwn().catch( ( error ) => console.error( error ) );
	},

	// isForSelf says whether somebody gets copies of what stays when they move.
	isForSelf( { from , to } ) {
		return from.id === to.id;
	},

	// keepOwn takes those without a question. The owner asked for them, and nobody else has anything to do
	// with them.
	async keepOwn() {
		const { items } = await Transport.send( "copies.list" );
		for ( const one of items ) {
			if ( !this.isForSelf( one ) || !one.takes || one.state !== "ready" ) continue;
			const { me , ask } = await Sharing.open( await Page.openAccount( one.to.id ) );
			await this.take( one , ( await Trust.of( me , ask , [ me ] ) ).get( me ) , () => {} );
		}
	},

	// agreedTo is what this browser keeps of an offer once its person has begun it or said yes to it.
	agreedTo( { from , to , what } ) {
		return JSON.stringify( [ from.id , to.id , what ] );
	},

	// isWanted says whether this person, or the owner, really has this sent.
	async isWanted( one ) {
		if ( this.isForSelf( one ) || await Store.kept( "given" , `copy ${one.id}` ) === this.agreedTo( one ) ) return true;
		if ( !one.by_owner ) return false;
		const { key_number , signature } = one.by_owner;
		const owners = await Trust.ownerChain( ( Owner.found ?? await Owner.catchUp() ).owner_texts , await Trust.root( one.from.id ) );
		const sign = owners.find( ( { number } ) => number === key_number )?.sign;
		return Boolean( sign ) && Crypt.check( Crypt.fromBase64( sign ) , "copy.offer" , [ one.id , one.from.id , one.to.id , one.what ] , Crypt.fromBase64( signature ) );
	},

	// sign says it for the owner, so that the browser of whoever has the docs asks nobody.
	async sign( { id , from , to , what } ) {
		await Owner.open();
		const { key } = await Owner.signer( Owner.secret );
		const signature = Crypt.base64( await Crypt.sign( key , "copy.offer" , [ id , from.id , to.id , what ] ) );
		await Transport.send( "copies.sign" , { id , key_number: Owner.version.list.key_number , signature } );
	},

	// follow goes on with the docs for somebody who came with an invite from this browser.
	async follow( one ) {
		if ( !one.is_by_me || one.by_owner || one.state !== "sealing" || one.what !== JSON.stringify( { kind: "all" } ) ) return;
		const { items } = await Transport.send( "accounts.list" );
		const own = items.find( ( { instance , is_over } ) => instance.id === one.to.instance.id && !is_over );
		if ( !own ) return;
		const { me , ask } = await Sharing.open( await Page.openAccount( own.id ) );
		const { state , person } = ( await Trust.of( me , ask , [ one.to.id ] ) ).get( one.to.id );
		if ( state !== "vouched" || await Store.kept( "given" , `like ${person}` ) !== one.from.id ) return;
		if ( one.gives ) this.begin( one ); else if ( !Owner.version.list.person ) await this.sign( one );
	},

	begin( one ) {
		Store.keep( "given" , `copy ${one.id}` , this.agreedTo( one ) );
		this.seal( one ).catch( ( error ) => console.error( error ) );
	},

	// seal seals all docs of an offer. After a break it starts anew, with the docs as they are then.
	seal( one ) {
		return navigator.locks.request( `lambda-copy ${one.id}` , { ifAvailable: true } , async ( lock ) => {
			// The host says what is on offer, and it could make one up.
			if ( !lock || !await this.isWanted( one ) ) return;
			const page = await Page.openAccount( one.from.id );
			const { me , ask } = await Sharing.open( page );
			const found = ( await Trust.of( me , ask , [ one.to.id ] ) ).get( one.to.id );
			const box = found.keys.get( found.newest )?.box;
			// Nobody is asked anything in the background. It waits until the person has said who it is.
			if ( [ "changed" , "new" ].includes( found.state ) || !box ) return;
			const { newest , all } = await Keys.of( one.from.id );
			const what = this.read( one.what );
			if ( what.kind === "lists" && !this.isForSelf( one ) ) throw new CannotOpen();
			const docs = await this.docsOf( page , what );
			const secret = Crypt.random( 32 );
			const about = { secret: Crypt.base64( secret ) , group: what.kind === "group" ? await this.groupName( page , what.group ) : null , collections: [] , docs: [] , files: [] };
			let [ number , size , part ] = [ 1 , 0 , [] ];
			const send = async ( at , inside , files = [] ) => {
				const sealed = Crypt.sealBox( Crypt.fromBase64( box ) , "carry.copy" , [ one.id , at , one.to.id ] , Crypt.utf8( JSON.stringify( inside ) ) );
				const signature = await Crypt.sign( all.get( newest ).signer , "carry.part" , [ one.id , at , one.to.id , Crypt.hash( null , sealed ) ] );
				await Transport.send( "copies.put" , { id: one.id , number: at , sealed: Crypt.base64( sealed ) , key_number: newest , signature: Crypt.base64( signature ) , files } );
			};
			const flush = async () => {
				if ( part.length === 0 ) return;
				await send( number++ , part , part.flatMap( ( { files } ) => files.map( ( { id } ) => id ) ) );
				[ size , part ] = [ 0 , [] ];
			};
			for ( let at = 0; at < docs.length; at += this.AT_ONCE ) {
				const some = docs.slice( at , at + this.AT_ONCE );
				const packed = [];
				await Files.each( some.map( ( doc , place ) => [ doc , place ] ) , async ( [ [ collection , doc ] , place ] ) => { packed[ place ] = await this.pack( page , collection , doc ); } );
				for ( const next of packed ) {
					const length = JSON.stringify( next ).length;
					if ( size > 0 && size + length > this.PART ) await flush();
					part.push( next );
					size += length;
					about.docs.push( [ next.collection , next.uuid , next.id ] );
					for ( const { id , key } of next.files ) about.files.push( [ id , Crypt.fileId( this.keyOf( Crypt.fromBase64( key ) , one.id ) ) ] );
				}
			}
			await flush();
			about.collections = [ ...new Set( about.docs.map( ( [ name ] ) => name ) ) ];
			await send( 0 , about );
			await Transport.send( "copies.ready" , { id: one.id , parts: number , docs: docs.length } );
		});
	},

	read( text ) {
		const what = JSON.parse( text );
		if ( !Fields.isObject( what ) || ![ "all" , "collection" , "group" , "doc" , "lists" ].includes( what.kind ) ) throw new CannotOpen();
		return what;
	},

	async groupName( page , id ) {
		const context = await Sharing.open( page );
		return ( await Sharing.names( context , [ id ] ) ).get( id )?.name || Text.get( "history.something" );
	},

	// docsOf gives what goes along: of everything and of a collection only what is the person's own, and
	// all of a group.
	async docsOf( page , what ) {
		const docs = [];
		for ( const collection of page.collections ) {
			if ( collection.is_throwaway || [ "collection" , "doc" ].includes( what.kind ) && collection.id !== what.collection ) continue;
			for ( const doc of await Docs.allOf( page , collection ) ) {
				const { owner , list , uuid } = doc.item;
				if ( what.kind === "doc" ? uuid === what.doc : what.kind === "group" ? list?.id === what.group : what.kind === "lists" ? owner === page.me.id && what.lists.includes( list?.id ) : owner === page.me.id ) docs.push( [ collection , doc ] );
			}
		}
		return docs;
	},

	async pack( page , collection , doc ) {
		const { id , uuid , delete_at } = doc.item;
		const place = { collection , id , copy: Docs.copy( page , collection ) , item: doc.item.sealed ? doc.item : null };
		const { items } = await Files.listOf( page , place , false );
		const files = ( await Files.openAll( page , place , items ) ).map( ( { item , key , info } ) => ( { id: item.id , piece: item.piece , size: item.size , key: Crypt.base64( key ) , info } ) );
		return { collection: collection.name , uuid , id , ...delete_at && { delete_at } , data: place.copy.dataOf( doc ) , files };
	},

	// keyOf gives a file the key of its copy, so that the two have nothing in common.
	keyOf( key , offer ) {
		return Crypt.subkey( key , "file.copy" , offer );
	},

	// Taking.

	taken( one ) {
		const details = [ Text.get( "copies.from_to" , { from: this.sideOf( one.from ) , to: this.sideOf( one.to ) } ) , Text.get( "copies.docs" , { count: one.docs } ) , Text.get( "copies.ends" , { time: Build.time( one.ends_at ) } ) ];
		const look = Build.button( Text.get( "copies.look" ) , () => Manage.enter( () => this.preview( one ) ) , "btn-primary" );
		return Build.row( { icon: "copy" , name: this.nameOf( one ) , details , buttons: [ look , this.refuse( one , "copies.refuse" ) ] } );
	},

	// open opens one part, if the one who it is said to be from has signed it.
	async open( one , sender , number , { sealed , key_number , signature } ) {
		const bytes = Crypt.fromBase64( sealed );
		const sign = sender.keys.get( key_number )?.sign;
		if ( !sign || !await Crypt.check( Crypt.fromBase64( sign ) , "carry.part" , [ one.id , number , one.to.id , Crypt.hash( null , bytes ) ] , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
		const { all } = await Keys.of( one.to.id );
		for ( const key of [ ...all.values() ].reverse() ) {
			let text;
			try { text = Crypt.openBox( Keys.boxOf( key ) , "carry.copy" , [ one.id , number , one.to.id ] , bytes ); } catch { continue; }
			return Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( text ) );
		}
		throw new CannotOpen();
	},

	// preview says what would come, and where something does not fit.
	async preview( one ) {
		await Owner.open();
		await Called.sure( null , [ one.from.id ] );
		const first = await Transport.send( "copies.part" , { id: one.id , number: 0 } );
		const sender = await this.trust( await Page.openAccount( one.to.id ) , one.from , [ first.key_number ] );
		const about = await this.open( one , sender , 0 , first );
		const { missing , may_make } = await Transport.send( "copies.prepare" , { id: one.id , collections: about.collections , make: false } );
		const page = await Page.openAccount( one.to.id );
		const closed = about.collections.filter( ( name ) => !missing.includes( name ) && page.collections.find( ( one ) => one.name === name )?.can_add !== true );
		const taken = await this.takenIds( page , one , about );
		const lines = [
			about.group !== null && Text.get( "copies.new_group" , { name: about.group } ),
			missing.length > 0 && Text.get( may_make ? "copies.make" : "copies.missing" , { names: missing.join( ", " ) } ),
			closed.length > 0 && Text.get( "copies.closed" , { names: closed.join( ", " ) } ),
			taken.length > 0 && Text.get( "copies.taken_ids" , { count: taken.length , names: taken.slice( 0 , this.NAMED ).join( ", " ) + ( taken.length > this.NAMED ? " …" : "" ) } ),
			Text.get( "copies.yours" ),
		];
		const counts = Map.groupBy( about.docs , ( [ name ] ) => name );
		const rows = [ ...counts ].map( ( [ name , docs ] ) => Build.row( { icon: "collection" , name , details: [ Text.get( "copies.docs" , { count: docs.length } ) ] } ) );
		const progress = Build.line( "" );
		progress.setAttribute( "role" , "status" );
		const take = Build.button( Text.get( "copies.take" ) , async () => {
			const left = await this.take( one , sender , ( done ) => { progress.textContent = Text.get( "copies.progress" , { done , count: one.docs } ); } );
			Manage.leave( left > 0 ? Text.get( "copies.saved_but" , { count: left } ) : Text.get( "copies.saved" ) );
		} , "btn-primary" );
		return [ this.nameOf( one ) , Build.card( this.sideOf( one.from ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , Build.rows( rows , Text.get( "copies.empty" ) ) , progress , Build.buttons( take ) ) ];
	},

	// isNear says whether both are in one instance. The original has its ID there, so no copy can have it.
	isNear( { from , to } ) {
		return from.instance.id === to.instance.id;
	},

	// isChosen says whether somebody gave a doc its ID. Any other one is a UUID.
	isChosen( id ) {
		return !ListText.isId( id );
	},

	// takenIds are the chosen IDs that something else has here.
	async takenIds( page , one , { docs } ) {
		const taken = [];
		if ( this.isNear( one ) ) return docs.filter( ( [ , , id ] ) => this.isChosen( id ) ).map( ( [ , , id ] ) => id );
		for ( const [ name , some ] of Map.groupBy( docs.filter( ( [ , , id ] ) => this.isChosen( id ) ) , ( [ name ] ) => name ) ) {
			const collection = page.collections.find( ( one ) => one.name === name );
			if ( !collection ) continue;
			await Docs.fetch( page , collection , some.map( ( [ , , id ] ) => id ) );
			const copy = Docs.copy( page , collection );
			taken.push( ...some.map( ( [ , , id ] ) => id ).filter( ( id ) => copy.find( id ) ) );
		}
		return taken;
	},

	// newId is the UUID of a copy. It is the same one when the work goes on after a break.
	newId( secret , uuid ) {
		return Crypt.uuidText( Crypt.subkey( secret , "doc.copy" , uuid ).slice( 0 , 16 ) );
	},

	// take saves everything and gives how many docs had no place. What is saved is gone from the host, so
	// it goes on where it was after a break. All of it is one step to undo.
	take( one , sender , tell ) {
		return navigator.locks.request( `lambda-copy ${one.id}` , async () => {
			const first = await Transport.send( "copies.part" , { id: one.id , number: 0 } );
			const about = await this.open( one , sender , 0 , first );
			await Transport.send( "copies.prepare" , { id: one.id , collections: about.collections , make: true } );
			const page = await Page.openAccount( one.to.id );
			const secret = Crypt.fromBase64( about.secret );
			const isNear = this.isNear( one );
			// The one that somebody chose is a word like any other, and never changes in a field.
			const pairs = about.docs.flatMap( ( [ , uuid , id ] ) => {
				const next = this.newId( secret , uuid );
				return this.isChosen( id ) ? [ [ uuid , isNear ? next : id ] ] : [ [ uuid , next ] , [ id , next ] ];
			});
			const ids = new Map( [ ...pairs , ...about.files ] );
			const act = { part_of: one.id };
			const list = about.group === null ? null : await this.group( page , one.id , about.group );
			let [ done , left ] = [ 0 , 0 ];
			for ( const number of first.left.filter( ( number ) => number !== 0 ) ) {
				const docs = await this.open( one , sender , number , await Transport.send( "copies.part" , { id: one.id , number } ) );
				await Files.each( docs , async ( doc ) => {
					const collection = page.collections.find( ( { name } ) => name === doc.collection );
					if ( collection?.can_add === true ) await this.save( page , collection , { one , number , secret , ids , list , isNear } , doc , act ); else left++;
					tell( ++done );
				});
				await Transport.send( "copies.took" , { id: one.id , number } );
			}
			await Transport.send( "copies.took" , { id: one.id , number: 0 } );
			return left;
		});
	},

	// group makes the new group of a copied one, with only this person in it.
	async group( page , offer , name ) {
		const context = await Sharing.open( page );
		const { lists , ask , me } = context;
		const secret = Crypt.base64( Crypt.subkey( lists.keys.all.get( lists.keys.newest ).own , "account.lists" ) );
		const id = Crypt.listFor( "list.shared" , [ me , offer , offer ] , secret );
		await lists.load( ask , [ { id } ] , true );
		if ( !lists.newest( id ) ) {
			await Called.learn( page.instance.id , id , name );
			await Sharing.save( page , context , { id , kind: "group" , name } , () => [ Sharing.manager( me ) ] );
		}
		return id;
	},

	async save( page , collection , { one , number , secret , ids , list , isNear } , doc , act ) {
		const data = this.relink( doc.data , ids );
		let [ id , isSame ] = [ doc.id , false ];
		if ( isNear || !this.isChosen( id ) ) id = ids.get( doc.uuid ); else {
			await Docs.fetch( page , collection , [ id ] );
			const copy = Docs.copy( page , collection );
			const found = copy.find( id );
			// It is there already if this goes on after a break.
			isSame = found !== null && !copy.isBroken( found ) && Fields.plain( copy.dataOf( found ) ) === Fields.plain( data );
			if ( found && !isSame ) id = this.newId( secret , doc.uuid );
		}
		const files = doc.files.map( ( file ) => {
			const key = Crypt.fromBase64( file.key );
			const read = async ( id , piece ) => ( await Transport.exchange( "copies.file" , { id: one.id , number , file: id , piece } , new Uint8Array() ) ).beside;
			return { id: ids.get( file.id ) , key: this.keyOf( key , one.id ) , info: file.info , blob: () => Files.whole( page , { item: file , key , info: file.info } , read ) };
		});
		const arrive = ( id ) => Arriving.save( page , collection.name , { id , data , files , delete_at: doc.delete_at , list , is_same: isSame } , "file" , one.id , act );
		try {
			await arrive( id );
		} catch ( error ) {
			// Somebody else here has a doc with that ID, which this person cannot see.
			if ( id !== doc.id || ![ "id_taken" , "not_found" ].includes( error.code ) ) throw error;
			id = this.newId( secret , doc.uuid );
			await arrive( id );
		}
		if ( list && isSame ) await Placing.share( page , collection , id , list , act );
	},

	// relink puts the new UUID where a field holds exactly the one of a doc or file that came too.
	relink( value , ids ) {
		if ( typeof value === "string" ) return ids.get( value ) ?? value;
		if ( Array.isArray( value ) ) return value.map( ( one ) => this.relink( one , ids ) );
		// A number that JavaScript cannot hold is an object too, and has to stay that one.
		if ( !Fields.isObject( value ) || JSON.isRawJSON( value ) ) return value;
		return Object.fromEntries( Object.entries( value ).map( ( [ name , one ] ) => [ name , this.relink( one , ids ) ] ) );
	},
};
