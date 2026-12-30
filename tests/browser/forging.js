// What a lying host has, and what it can put in place of a doc.
import { expect } from "./fixtures.js";
import { answering , make , run } from "./share.js";

export const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
export const watch = ( page ) => page.evaluate( () => { window.asked = []; Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; }; } );
export const keepUp = ( page ) => page.evaluate( () => Sharing.keepUp( Page.current ) );
export const agree = ( page ) => page.evaluate( () => { Ask.show = async () => true; } );
export const syncAll = ( page ) => page.evaluate( async () => { const collection = Docs.collection( Page.current , { collection: "cards" } ); await Docs.sync( Page.current , collection ); await new Promise( ( resolve ) => { setTimeout( resolve , 600 ); } ); } );
export const capture = ( page , id ) => page.evaluate( async ( id ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	await Docs.sync( Page.current , collection );
	const copy = Docs.copy( Page.current , collection );
	const { newest , all } = copy.keys;
	const { item } = copy.find( id );
	const own = { me: Page.current.me.id , number: newest , own: Crypt.base64( all.get( newest ).own ) , collection: copy.id };
	if ( !item.list ) return own;
	const number = copy.lists.newest( item.list.id ).secret.number;
	return { ...own , list: item.list.id , secretNumber: number , secret: Crypt.base64( copy.lists.secret( item.list.id , number ) ) };
} , id );
export const removeDevice = ( page ) => page.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); await Keys.of( Page.current.me.id , true ); return ( await Keys.of( Page.current.me.id ) ).newest; } );

// tools puts what a lying host has into a shell.
export const tools = ( page ) => page.evaluate( () => {
	window.evil = {
		signer: async ( own ) => ( await Crypt.signer( Crypt.subkey( Crypt.fromBase64( own ) , "account.sign" ) ) ).key,
	};
});

export const makeManagedGroup = async ( { owner , mine , other } , id ) => {
	const group = await run( mine , ( id ) => host.groups.create( id ) , id );
	await answering( owner , "yes" , () => run( mine , ( id , account ) => host.groups.change( id , { account , can: "change" , manages: true } ).then( () => "" ) , group.id , other ) );
	expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
	return group;
};

// What a lying host can put in place of a doc: signed with the older key, under the older secret.
export const forger = ( page ) => page.evaluate( () => {
	window.forge = async ( copy , old , before , title , { right , isNew } = {} ) => {
		const key = Crypt.random( 32 );
		const item = isNew ? { id: isNew , uuid: Transport.newId() , revision: 1 , mode: "end-to-end" , deleted: false , owner: old.me , created_at: new Date().toISOString() , changed_at: new Date().toISOString() } : { ...Copy.givenOf( before ) , revision: before.revision + 1 , deleted: false , owner: before.owner ?? old.me , mode: "end-to-end" , created_at: new Date().toISOString() , changed_at: new Date().toISOString() };
		const list = item.list;
		if ( list ) { item.by = old.me; item.list = { ...before.list , secret: old.secretNumber }; }
		const wrapped = list
			? Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , copy.id ) , "doc.key.list" , [ copy.id , item.uuid , old.list , old.secretNumber ] , key )
			: Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.collection" , copy.id ) , "doc.key.account" , [ copy.id , item.uuid , old.number ] , key );
		const body = Crypt.seal( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( JSON.stringify( { title , lines: [] } ) ) );
		item.sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: old.number , body: Crypt.base64( body ) };
		let [ signer , more ] = [ await evil.signer( old.own ) , {} ];
		if ( right ) {
			const [ id , own ] = [ Transport.newId() , await Crypt.signer( Crypt.random( 32 ) ) ];
			const text = JSON.stringify( { id , kind: "key" , account: old.me , sign: Crypt.base64( own.publicKey ) , box: Crypt.base64( Crypt.boxPair( Crypt.random( 32 ) ).publicKey ) , collections: { [ copy.id ]: "change" } } );
			const all = JSON.stringify( { account: old.me , number: 1 , previous: null , rights: { [ id ]: Crypt.hashText( text ) } } );
			const sign = async ( label , text ) => ( { text , signature: Crypt.base64( await Crypt.sign( signer , label , [ text ] ) ) , key_number: old.number } );
			more = { rights: { [ id ]: await sign( "account.right" , text ) } , rights_lists: { [ old.me ]: await sign( "account.rights" , all ) } };
			item.sealed.right = id;
			signer = own.key;
		}
		item.sealed.signature = Crypt.base64( await Crypt.sign( signer , list ? "doc.shared" : "doc.change" , copy.fields( item , item.sealed , wrapped , body ) ) );
		return { item , more };
	};
	// withhold has the host keep back a list for one round, as if the account were off it.
	window.withhold = async ( page , collection , list ) => {
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb === "lists.read" ) return { ...answer , items: answer.items.filter( ( { id } ) => id !== list ) };
			return verb === "docs.changes" ? { ...answer , items: [] , lost: [ { list } ] } : answer;
		};
		await Docs.sync( page , collection );
		Docs.ask = ask;
		return Docs.copy( page , collection ).lists.newest( list ) === null;
	};
	window.state = async ( copy , by ) => ( { heard: await Trust.heardOf( by ) , syncedAt: copy.syncedAt } );
});
export const pause = ( page ) => page.evaluate( () => new Promise( ( resolve ) => { setTimeout( resolve , 600 ); } ) );
