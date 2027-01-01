// Docs that only a browser can open, on their way to another instance. The browser of whoever they
// belong to checks each one as it does when it opens them, seals its key for the new place and signs
// it there. What is in a doc stays as it is, so it does not go back to the host.
const Carrying = {
	// How often the group of a new place is made to fit.
	TRIES: 10,

	// keepUp goes on with the moves of this person, from an open page or from the home screen. Whoever has
	// only apps with addresses of their own opens no page here.
	async keepUp( page = null ) {
		// At an app's own address there are only the keys of that app.
		if ( Shell.main || !Owner.isOpen ) return;
		const { items } = await Transport.send( "carry.list" );
		for ( const { id , account , is_group , carrier , state } of items ) {
			const own = is_group ? carrier : account;
			if ( [ "switched" , "clearing" ].includes( state ) || !Owner.found?.accounts.some( ( one ) => one.id === own ) ) continue;
			// One that does not work keeps no other from it.
			try { await this.carry( page ?? await Page.openAccount( own ) , id ); } catch ( error ) { console.error( error ); }
		}
	},

	// carry does all that waits in a move. Only one tab does it.
	carry( page , id ) {
		return navigator.locks.request( `lambda-carry ${id}` , { ifAvailable: true } , async ( lock ) => {
			if ( !lock ) return;
			const [ copies , failed , sent ] = [ new Map() , new Set() , new Set() ];
			for ( let tries = this.TRIES; ; ) {
				const due = await Transport.send( "carry.due" , { id , without: [ ...failed ] } );
				await this.sign( page , id , due );
				if ( due.group && !due.group.is_ready ) {
					// Somebody can change the group at the same time, but not for ever.
					if ( tries-- === 0 ) throw new Error( "The group changes all the time." );
					await this.makeGroup( id , due );
					continue;
				}
				if ( due.items.length === 0 ) break;
				// The same state again would go on for ever.
				const stateOf = ( { uuid , revision } ) => `${uuid} ${revision}`;
				for ( const { doc } of due.items ) if ( sent.has( stateOf( doc ) ) ) failed.add( doc.uuid );
				due.items = due.items.filter( ( { doc } ) => !failed.has( doc.uuid ) );
				const docs = await this.seal( page , due , copies , failed );
				for ( const doc of docs ) sent.add( stateOf( doc ) );
				if ( docs.length > 0 ) await Transport.send( "carry.put" , { id , docs } );
			}
			// The rest waits, and the owner sees how many those are.
			if ( failed.size > 0 ) throw new Error( `${failed.size} docs cannot be carried.` );
		});
	},

	// sign makes the keys of the new account, and says as the old one where that goes.
	async sign( page , id , { from , account , group , went , needs_keys , needs_signature } ) {
		const input = {};
		if ( needs_keys ) input.keys = await Owner.account( account , Owner.version.list.key_number , Owner.secret );
		if ( needs_signature ) input.went = await this.signedWent( page , went , from.account , group ? [ "list" , group.id , group.into ] : [ "account" , from.account , account ] );
		if ( Object.keys( input ).length === 0 ) return;
		await Transport.send( "carry.put" , { id , ...input } );
		if ( needs_keys ) await Owner.catchUp();
	},

	async signedWent( page , went , by , [ what , from , to ] ) {
		const owners = await Trust.ownerChain( ( Owner.found ?? await Owner.catchUp() ).owner_texts , await Trust.root( page.me.id ) );
		const { newest , all } = await Keys.of( by );
		const signed = [];
		for ( const { text , signatures } of went ) {
			const { kind , from: old , to: next } = JSON.parse( text );
			// Only the owner moves somebody, so the host cannot have them sign anything else.
			if ( kind !== what || next !== to || ![ from , to ].includes( old ) || !await Went.isByOwner( { text , signatures } , owners ) ) throw new CannotOpen();
			const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "merged.into" , [ text ] ) );
			signed.push( { text , signatures: [ { account: by , key_number: newest , signature } ] } );
		}
		if ( signed.length === 0 ) throw new CannotOpen();
		return signed;
	},

	// makeGroup makes the group of the new place, or changes it until it has those of the old one, and
	// gives it the secret of the old one, so that old copies open. Whom the host names for the new place
	// has to be the same person as in the old one.
	async makeGroup( id , { instance , account , from , group } ) {
		const [ old , there ] = [ await Page.openAccount( from.account ) , await Page.openAccount( account ) ];
		const [ before , after ] = [ await Sharing.open( old ) , await Sharing.open( there ) ];
		await before.lists.load( before.ask , [ { id: group.id } ] , true );
		const list = before.lists.newest( group.id );
		if ( list?.number !== group.number ) return;
		await Sharing.proven( before , group.id );
		const accounts = new Map( group.members.map( ( one ) => [ one.was , one.account ] ) );
		const [ were , are ] = await Promise.all( [ Trust.of( from.account , before.ask , [ ...accounts.keys() ] ) , Trust.of( account , after.ask , [ ...accounts.values() ] ) ] );
		for ( const [ was , now ] of accounts ) if ( Trust.whose( were.get( was ) ) !== Trust.whose( are.get( now ) ) ) throw Trust.changed( account , now );
		const members = list.members.filter( ( one ) => accounts.has( one.account ) ).map( ( one ) => ( { ...one , account: accounts.get( one.account ) } ) );
		await after.lists.load( after.ask , [ { id: group.into } ] , true );
		const made = after.lists.newest( group.into );
		const isSame = made?.members.length === members.length && members.every( ( one ) => ListText.isSameMember( one , ListText.member( made , `account ${one.account}` ) ?? {} ) );
		if ( !isSame ) {
			await Called.learn( instance , group.into , group.name );
			await Sharing.insist( there , after , [ group.into ] , () => after.lists.save( after.ask , { id: group.into , kind: "group" , name: group.name } , () => members ) );
		}
		const { secret } = after.lists.newest( group.into );
		const value = before.lists.secret( group.id , list.secret.number );
		const key = Crypt.base64( Crypt.sealBox( Crypt.fromBase64( secret.box ) , "list.key" , [ group.id , list.secret.number , group.into ] , value ) );
		await Transport.send( "carry.put" , { id , group: { number: list.number , secret: list.secret.number , key_number: secret.number , key } } );
	},

	// seal gives the docs of a batch for the new place. One that is not as it should be is left out.
	async seal( page , { instance , account , from , items , group , ...proofs } , copies , failed ) {
		const keys = await Keys.of( account );
		const into = group && items.length > 0 ? await this.groupThere( account , group ) : null;
		const docs = [];
		for ( const [ collection , some ] of Map.groupBy( items , ( { collection } ) => collection ) ) {
			if ( !copies.has( collection ) ) copies.set( collection , await this.open( page , from , collection ) );
			const copy = copies.get( collection );
			const take = ( some ) => copy.take( { ...proofs , items: some.map( ( { doc } ) => doc ) } , ++Copy.clock , false );
			// A single one that is wrong would keep all the others back.
			const isRight = await take( some ).then( () => true , () => false );
			for ( const one of some ) {
				try {
					if ( !isRight ) await take( [ one ] );
					docs.push( await this.sealOne( copy , new Copy( one.to , instance , account ) , keys , one , into ) );
				} catch ( error ) {
					console.error( error );
					failed.add( one.doc.uuid );
				}
			}
		}
		return docs;
	},

	// groupThere gives what docs need to come under the new group.
	async groupThere( account , { id , into } ) {
		const { lists , ask } = await Sharing.open( await Page.openAccount( account ) );
		await lists.load( ask , [ { id: into } ] , true );
		lists.needProven( into );
		const { number , secret } = lists.newest( into );
		return { old: id , lists , list: { id: into , number , secret: secret.number } };
	},

	// open gives the docs of the old place as this browser knows them, so that the host cannot have an
	// older state of one carried. Nothing of it is kept here again.
	async open( page , { instance , account } , collection ) {
		const copy = new Copy( collection , instance , account );
		// What is shared goes by lists that only this account gets to.
		const own = page.me.id === account ? page : await Page.openAccount( account );
		copy.ask = ( verb , input ) => Docs.ask( own , verb , input );
		await copy.open();
		return copy;
	},

	async sealOne( copy , there , { newest , all } , { collection , to , id , doc: { uuid , revision } } , into ) {
		const item = copy.docs.get( uuid )?.item;
		// It did not take a state that somebody made who may not any more.
		if ( item?.revision !== revision || !item.sealed || into && item.list?.id !== into.old ) throw copy.bad( uuid );
		const key = copy.keyOf( item );
		const list = into?.list;
		const wrapped = list
			? Crypt.seal( into.lists.forCollection( list.id , list.secret , to ) , "doc.key.list" , [ to , uuid , list.id , list.secret ] , key )
			: Crypt.seal( Keys.forCollection( all.get( newest ) , to ) , "doc.key.account" , [ to , uuid , newest ] , key );
		Crypt.wipe( key );
		const { action , body , files_keys } = item.sealed;
		const next = { id , uuid , revision , deleted: item.deleted , by: there.account , ...list && { list } };
		const fields = there.fields( next , { action , key_number: newest , files_keys } , wrapped , Crypt.fromBase64( body ) );
		const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , list ? "doc.shared" : "doc.change" , fields ) );
		return { ...list && { list } , uuid , collection , revision , account: there.account , key_number: newest , key: Crypt.base64( wrapped ) , ...files_keys && { files_keys } , signature };
	},

	// follow has a change that waits go where its account is now. It gives the page to send it with, or
	// null if the account went nowhere.
	async follow( entry ) {
		const went = await Transport.send( "carry.went" , { account: entry.account } ).catch( ( error ) => {
			if ( error.code === "not_found" ) return null;
			throw error;
		});
		if ( !went ) return null;
		const page = await Page.openApart( entry.path , went.account );
		if ( page.address ) return null;
		const ids = new Map( went.renamed.map( ( { collection , was , now } ) => [ `${collection}/${was}` , now ] ) );
		const moved = ( one ) => {
			const of = went.collections[ one.of ] ?? one.of;
			const id = ids.get( `${of}/${one.id}` ) ?? one.id;
			return { ...one , of , id , ...one.input?.id === one.id && { input: { ...one.input , id } } };
		};
		const [ changes , questions ] = [ entry.changes.map( moved ) , entry.questions.map( moved ) ];
		Object.assign( entry , { account: went.account , instance: went.instance , path: page.start || "/" , key: went.collections[ entry.key ] ?? entry.key , changes , questions } );
		return page;
	},

	// start moves somebody to another instance, as the owner. `preview` is what they saw of it.
	async start( { account , to , role , picks = [] , joins = false } , { into , preview , went = [] } ) {
		return Transport.send( "carry.start" , { account , to , role , picks , joins , into , preview , went: await this.wentTo( "account" , account , into , went ) } );
	},

	// startGroup does the same for a group. Whoever moves with it goes after it, each with a role there.
	async startGroup( wanted , { into , preview , members } ) {
		const { id } = await Transport.send( "carry.start" , { ...wanted , into , preview , went: await this.wentTo( "list" , wanted.group , into ) } );
		for ( const { account } of members.filter( ( { place } ) => place === "move" ) ) {
			const next = { account , to: wanted.to , role: "user" };
			await this.start( next , await Transport.send( "carry.plan" , next ) );
		}
		return id;
	},

	// wentTo is the signed text that something goes somewhere. An account that was merged and came back
	// has earlier ones.
	async wentTo( kind , from , to , before = [] ) {
		const chain = Went.read( before , kind ).get( from ) ?? [];
		if ( await Went.isOlder( from , chain ) ) throw new CannotOpen();
		const last = chain.at( -1 );
		const text = JSON.stringify( { kind , from , to , number: ( last?.number ?? 0 ) + 1 , previous: last?.hash ?? null } );
		const { key } = await Owner.signer( Owner.secret );
		const signature = Crypt.base64( await Crypt.sign( key , "merged.into" , [ text ] ) );
		return [ { text , signatures: [ { key_number: Owner.version.list.key_number , signature } ] } ];
	},
};
