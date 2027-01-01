// Somebody sends a copy of docs to somebody else. The browser of the one seals them, and the browser
// of the other saves them as its own.
import { another , expect , isOpen , join , test } from "./fixtures.js";
import { offer , offers , openApp , send , take } from "./copying.js";
import { body , choose } from "./exporting.js";
import { second } from "./moving.js";
import { answering , make , openApp as openPage , read , run , settle , together } from "./share.js";

test.use( { isAlone: "copies" } );
test.setTimeout( 60_000 );

for ( const isReadable of [ false , true ] ) test( `somebody here takes a copy of ${isReadable ? "host-readable" : "end-to-end"} docs` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host , isReadable } , "Robin" , async ( { page , mine , theirs , sam , other } ) => {
		// Both kinds are in one instance.
		const chosen = `chosen-${isReadable}`;
		const ids = await run( theirs , async () => {
			const board = await host.docs.create( "cards" , { title: "Board" , lines: [] } );
			const card = await host.docs.create( "cards" , { title: "Card" , lines: [ board.id , `not only ${board.id}` ] } );
			const file = await host.files.put( "cards" , card.id , new File( [ "what is in it" ] , "note.txt" , { type: "text/plain" } ) );
			await host.docs.set( "cards" , card.id , { picture: file.id } );
			return [ board.id , card.id , file.id ];
		});
		expect( await make( theirs , chosen ) ).toBe( "" );
		await offer( page , other , sam , { kind: "all" } );
		// The notification leads there.
		await take( owner , host , "3 docs" , chosen );
		expect( await offers( owner ) ).toEqual( [] );

		const frame = await openApp( owner , host , sam );
		const docs = await run( frame , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { id , data } ) => ( { id , ...data } ) ) ) );
		const named = ( title ) => docs.find( ( one ) => one.title === title );
		expect( docs.map( ( { title } ) => title ).sort() ).toEqual( [ "Board" , "Card" , chosen ] );
		for ( const { id } of docs ) expect( [ ...ids , chosen ] ).not.toContain( id );
		// The card points at the copy of the board, and a longer text stays as it is.
		expect( named( "Card" ).lines ).toEqual( [ named( "Board" ).id , `not only ${ids[ 0 ]}` ] );
		expect( named( "Card" ).picture ).not.toBe( ids[ 2 ] );
		expect( await run( frame , ( id ) => host.files.get( id ).then( ( { blob } ) => blob.text() ) , named( "Card" ).picture ) ).toBe( "what is in it" );
		// Neither follows the other.
		expect( await run( frame , ( id ) => host.docs.set( "cards" , id , { title: "Mine" } ).then( () => "" ) , named( "Board" ).id ) ).toBe( "" );
		expect( await read( theirs , ids[ 0 ] ) ).toBe( "Board" );
	});
});

test( "nobody takes what the host has changed or made up" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Vic" , async ( { page , theirs , sam , other } ) => {
		await make( theirs , "one" );
		await offer( page , other , sam , { kind: "all" } );
		await owner.goto( `${host.address}/_host/copies` );
		await isOpen( owner );
		const tries = await owner.evaluate( async () => {
			await Owner.open();
			const [ one ] = ( await Transport.send( "copies.list" ) ).items;
			const first = await Transport.send( "copies.part" , { id: one.id , number: 0 } );
			const { me , ask } = await Sharing.open( await Page.openAccount( one.to.id ) );
			const sender = ( await Trust.of( me , ask , [ one.from.id ] ) ).get( one.from.id );
			const opens = ( number , part , offer = one ) => Copies.open( offer , sender , number , part ).then( () => "opens" , ( error ) => error.constructor.name );
			// The host knows the public key of whoever it is for, and can seal something for them.
			const own = ( await Trust.of( me , ask , [ one.to.id ] ) ).get( one.to.id );
			const sealed = Crypt.sealBox( Crypt.fromBase64( own.keys.get( own.newest ).box ) , "carry.copy" , [ one.id , 0 , one.to.id ] , Crypt.utf8( "{}" ) );
			return [ await opens( 0 , first ) , await opens( 1 , first ) , await opens( 0 , first , { ...one , id: Transport.newId() } ) , await opens( 0 , { ...first , sealed: Crypt.base64( sealed ) } ) ];
		});
		expect( tries ).toEqual( [ "opens" , "CannotOpen" , "CannotOpen" , "CannotOpen" ] );
		// A browser seals only what its own person has offered.
		const [ made ] = await offers( page );
		const { id: madeUp } = await send( page , "copies.offer" , { from: other , to: sam , what: JSON.stringify( { kind: "all" } ) , name: "" } );
		await page.evaluate( () => Copies.keepUp() );
		const all = new Map( ( await offers( page ) ).map( ( one ) => [ one.id , one.state ] ) );
		expect( [ all.get( made.id ) , all.get( madeUp ) ] ).toEqual( [ "ready" , "sealing" ] );
		await send( page , "copies.refuse" , { id: madeUp } );
		// Nobody but the two can read it, and nobody can offer the file of somebody else.
		const [ { id } ] = await offers( page );
		expect( await send( page , "copies.part" , { id , number: 0 } ) ).toBe( "not_found" );
		await send( owner , "copies.refuse" , { id } );
		expect( await offers( page ) ).toEqual( [] );
	});
});

test( "a copied group is a new one of whoever takes it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Uli" , async ( { page , theirs , sam , other } ) => {
		const group = await run( theirs , async () => {
			const { id } = await host.groups.create( "Garden" );
			await host.docs.create( "cards" , { title: "Roses" , lines: [] } , { group: id } );
			await host.docs.create( "cards" , { title: "Private" , lines: [] } );
			return id;
		});
		await offer( page , other , sam , { kind: "group" , group } );
		await take( owner , host , "Garden" );
		const frame = await openApp( owner , host , sam );
		const made = await run( frame , async () => {
			const [ group ] = ( await host.groups.list() ).filter( ( { name } ) => name === "Garden" );
			const docs = ( await host.docs.list( "cards" ) ).filter( ( { data } ) => [ "Roses" , "Private" ].includes( data.title ) );
			return { id: group.id , members: ( await host.groups.members( group.id ) ).length , docs: docs.map( ( { data , list } ) => [ data.title , list?.id === group.id ] ) };
		});
		expect( made.id ).not.toBe( group );
		expect( made.members ).toBe( 1 );
		expect( made.docs ).toEqual( [ [ "Roses" , true ] ] );
	});
});

test( "an invite makes somebody like one who is there" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Kim" , async ( { page , theirs , other } ) => {
		await make( theirs , "kept" );
		await send( owner , "members.set_limits" , { account: other , limits: { requests: 77 } } );
		await owner.goto( `${host.address}/_host/people` );
		await isOpen( owner );
		const link = await owner.evaluate( async ( account ) => {
			const { items } = await Transport.send( "accounts.list" );
			return ( await Letting.invite( items[ 0 ].id , "user" , { like: { account , limits: true , docs: true } } ) ).link;
		} , other );
		await another( browser , async ( third ) => {
			await join( third , link , "Lee" );
			await isOpen( third );
			const [ { to , state } ] = await offers( page );
			expect( [ to.name , state ] ).toEqual( [ "Lee" , "sealing" ] );
			expect( ( await send( owner , "everyone.look" , { account: to.id } ) ).use.limits.requests ).toBe( 77 );
			await owner.evaluate( async () => { await Letting.vouch(); Trust.accounts.clear(); await Copies.keepUp(); } );
			expect( ( await offers( page ) )[ 0 ].by_owner ).toBeTruthy();
			await page.evaluate( async () => { Trust.accounts.clear(); await Copies.keepUp(); } );
			await expect.poll( async () => ( await offers( page ) )[ 0 ].state ).toBe( "ready" );
			await take( third , host );
		});
	});
});

test( "somebody saves a file with their docs, and the owner brings it in for them" , async ( { owner , browser , host } , info ) => {
	await together( { owner , browser , host , isReadable: true } , "Nell" , async ( { page , theirs , sam , other } ) => {
		expect( await make( theirs , "filed" ) ).toBe( "" );
		await page.goto( `${host.address}/_host/copies` );
		const card = body( page ).locator( ".card" , { has: page.getByRole( "heading" , { name: "A file for another host" } ) } );
		await card.getByLabel( "Passphrase" , { exact: true } ).fill( "a long passphrase" );
		await card.getByLabel( "Passphrase again" ).fill( "a long passphrase" );
		await card.getByRole( "button" , { name: "Make it" } ).click();
		const waiting = page.waitForEvent( "download" );
		await card.getByRole( "link" , { name: "Download" } ).click( { timeout: 30_000 } );
		const file = info.outputPath( "nell.export" );
		await ( await waiting ).saveAs( file );

		const again = await openApp( page , host , other );
		await run( again , async () => {
			await host.docs.delete( "cards" , "filed" );
			await host.send( "docs.purge" , { collection: "cards" , id: "filed" } );
		});
		expect( await read( again , "filed" ) ).toBe( "not_found" );

		await owner.goto( `${host.address}/_host/apps` );
		await body( owner ).getByRole( "button" , { name: "Import" , exact: true } ).click();
		await choose( owner , body( owner ) , file );
		const gets = body( owner ).getByLabel( "Who gets the docs" );
		await expect( gets ).toHaveValue( other );
		// Somebody else gets them here, as on a host where nobody is the same person.
		await gets.selectOption( sam );
		await expect( body( owner ) ).toContainText( "1 new" );
		await body( owner ).getByRole( "button" , { name: "Import" , exact: true } ).click();
		await expect( body( owner ) ).toContainText( "Taken: 1 docs" );
		const mine = await openApp( owner , host , sam );
		await expect.poll( () => read( mine , "filed" ) ).toBe( "filed" );
		expect( await read( again , "filed" ) ).toBe( "not_found" );
	});
});

test( "nothing goes unasked to a place where the host can read it" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	expect( await make( await openPage( owner , host ) , "sealed" ) ).toBe( "" );
	const there = await second( owner , "Readable" );
	const reads = await owner.evaluate( async ( there ) => {
		const { items } = await Transport.send( "collections.all" );
		const { id , text } = items.find( ( one ) => one.instance.id === there && one.name === "cards" );
		await Transport.send( "collections.save" , { id , instance: there , base: text , text: "name: cards\nnew_docs: {encryption: host-readable}\n" } );
		await InstanceList.makeAccount( there , "Sam" , "owner" );
		const { items: accounts } = await Transport.send( "accounts.list" );
		const own = accounts.find( ( { instance } ) => instance.id === there ).id;
		window.receiver = ( await Transport.send( "copies.people" , { from: Page.current.me.id } ) ).items.find( ( { id } ) => id === own );
		return window.receiver.reads;
	} , there );
	expect( reads ).toContain( "cards" );
	const offered = () => owner.evaluate( () => Copies.offer( Page.current.me.id , window.receiver , { kind: "all" } , "" ).then( () => "" , ( { code } ) => code ) );
	expect( await answering( owner , "no" , offered ) ).toBe( "not_allowed" );
	expect( await offers( owner ) ).toEqual( [] );
	expect( await answering( owner , "yes" , offered ) ).toBe( "" );
	await expect.poll( async () => ( await offers( owner ) ).map( ( { state } ) => state ) ).toEqual( [ "ready" ] );
});
