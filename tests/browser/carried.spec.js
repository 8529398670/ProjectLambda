// Old copies of a doc that was carried here from another account, instance and collection. They were
// signed there, and a browser takes them only if signed texts lead from there to here.
import { expect , test } from "./fixtures.js";
import { make , openApp , run , settle } from "./share.js";

test.use( { isReadable: false } );

// carried has the host give an old copy that another account of the owner signed elsewhere. `lie`
// changes what the host says of where that account went, and then the same is asked again with `later`.
const carried = ( owner , id , lie , later = null ) => owner.evaluate( async ( [ id , lie , later ] ) => {
	// A page cannot make these any more once it waited for something.
	const [ first_lie , second_lie ] = [ lie , later ].map( ( one ) => one && ( 0 , eval )( `( ${one} )` ) );
	await Owner.open();
	const page = Page.current;
	const [ me , old , there ] = [ page.me.id , Transport.newId() , { instance: Transport.newId() , collection: Transport.newId() } ];
	const { ask } = Docs;
	const [ own ] = ( await ask.call( Docs , page , "people.keys" , { accounts: [ me ] } ) ).items;
	const number = Owner.version.list.key_number;
	const made = await Owner.account( old , number , Owner.secret );
	const keys = ( await Keys.make( Owner.secret , [ made ] , number ) ).get( old );
	const text = ( from , to , at , before ) => JSON.stringify( { kind: "account" , from , to , number: at , previous: before ? Crypt.hashText( before ) : null } );
	const sign = async ( key , value ) => Crypt.base64( await Crypt.sign( key , "merged.into" , [ value ] ) );
	const signed = async ( value ) => ( { text: value , signatures: [
		{ key_number: number , signature: await sign( ( await Owner.signer( Owner.secret ) ).key , value ) },
		{ account: old , key_number: number , signature: await sign( keys.all.get( number ).signer , value ) },
	]});
	const first = text( old , me , 1 );
	const second = text( old , old , 2 , first );
	const went = { texts: [ await signed( first ) , await signed( second ) ] , owner_texts: own.texts };
	const other = await signed( text( old , Transport.newId() , 1 ) );
	const tell = ( change ) => {
		const said = structuredClone( went );
		change( said , { other , me } );
		return said;
	};
	const from = new Copy( there.collection , there.instance , old );
	from.keys = keys;
	let said = tell( first_lie );
	const { of } = Keys;
	Keys.of = function( account , ...rest ) { return account === old ? keys : of.call( this , account , ...rest ); };
	Docs.ask = async function( page , verb , input , ...rest ) {
		if ( verb === "people.keys" ) {
			const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( id ) => id !== old ) } , ...rest );
			const item = { ...own , account: old , keys: [ { text: made.public , signature: made.signature } ] , known: [] , ...said.texts && { went: said } };
			return { ...answer , items: [ ...answer.items , ...input.accounts.includes( old ) ? [ item ] : [] ] };
		}
		const answer = await ask.call( this , page , verb , input , ...rest );
		if ( verb !== "docs.copies" ) return answer;
		const [ last ] = answer.items;
		const { item } = await from.seal( { uuid: last.uuid , revision: last.revision - 1 , sealed: {} } , "old-id" , { title: "From there" } , false , { action_id: Transport.newId() } , null , undefined , [] );
		return { ...answer , items: [ { ...last , sealed: { ...item.sealed , signed_in: { ...there , account: old , id: "old-id" } } } ] };
	};
	const read = async () => {
		Trust.accounts.clear();
		const { result , error } = await Docs.answer( page , { verb: "docs.copies" , input: { collection: "cards" , id } } );
		return error?.code ?? result.items[ 0 ].data.title;
	};
	try {
		const found = [ await read() ];
		if ( second_lie ) {
			said = tell( second_lie );
			found.push( await read() );
		}
		return found;
	} finally {
		Object.assign( Docs , { ask } );
		Object.assign( Keys , { of } );
		Trust.accounts.clear();
	}
} , [ id , String( lie ) , later && String( later ) ] );

const begin = async ( owner , host , id ) => {
	// Each save leaves an old copy.
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}\njoin_saves: 0s" );
	const frame = await openApp( owner , host );
	await make( frame , id );
	for ( const title of [ "Two" , "Three" ] ) await run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
	return frame;
};

test( "an old copy from another place opens" , async ( { owner , host } ) => {
	await begin( owner , host , "carried" );
	expect( await carried( owner , "carried" , () => {} ) ).toEqual( [ "From there" ] );
	// The docs went on from here and back, so one text is enough.
	expect( await carried( owner , "carried" , ( said ) => said.texts.pop() ) ).toEqual( [ "From there" ] );
});

test( "a host that lies about where an account went is not believed" , async ( { owner , host } ) => {
	await begin( owner , host , "lied" );
	const lies = {
		"says nothing": ( said ) => { delete said.texts; },
		"leaves the first one out": ( said ) => said.texts.shift(),
		"makes one up": ( said , { me } ) => { said.texts = [ { ...said.texts[ 0 ] , text: said.texts[ 0 ].text.replace( me , crypto.randomUUID() ) } ]; },
		"leads to somebody else": ( said , { other } ) => { said.texts = [ other ]; },
		"without the owner": ( said ) => said.texts[ 0 ].signatures.shift(),
		"without the account": ( said ) => said.texts[ 0 ].signatures.pop(),
		"with another kind": ( said ) => { said.texts[ 0 ].text = said.texts[ 0 ].text.replace( "account" , "person" ); },
	};
	for ( const [ about , lie ] of Object.entries( lies ) ) expect( await carried( owner , "lied" , lie ) , about ).toEqual( [ "bad_doc" ] );
});

test( "a host cannot go back to an older text" , async ( { owner , host } ) => {
	await begin( owner , host , "older" );
	expect( await carried( owner , "older" , () => {} , ( said ) => said.texts.pop() ) ).toEqual( [ "From there" , "bad_doc" ] );
});
