// Four people share, leave, change and save at random, and after each step everybody has exactly
// what the plain rules here say. sharing.rs does the same with docs that the host can read.
import { another , expect , invite , isOpen , join , test } from "./fixtures.js";
import { randomly } from "./random.js";
import { openApp , run } from "./share.js";

test.use( { isAlone: true , requests: 1_000_000 } );

const STEPS = 2000;
const RIGHTS = [ "read" , "add" , "change" ];

// Rules says who may do what. A group is { maker , members }, with the right and whether they
// manage it for each person. A doc is { id , owner , title , group , members }: under a group of
// its own, or with what each person and group on its list may do.
class Rules {
	groups = [];
	docs = [];

	// of gives what a person may do with a doc, or null.
	of( who , { owner , group , members } ) {
		if ( group !== null ) return this.groups[ group ].members.get( who ) ?? null;
		if ( !members ) return who === owner ? { can: 2 , manages: true } : null;
		const own = [ members.get( who ) , ...this.groups.map( ( { members: inside } , at ) => {
			const [ all , one ] = [ members.get( `group ${at}` ) , inside.get( who ) ];
			return all && one && { can: Math.min( all.can , one.can ) , manages: false };
		} ) ].filter( Boolean );
		return own.length === 0 ? null : { can: Math.max( ...own.map( ( { can } ) => can ) ) , manages: own.some( ( { manages } ) => manages ) };
	}

	mayShare( who , doc ) {
		const own = this.of( who , doc );
		return own !== null && ( own.manages || own.can === 2 && doc.owner === who );
	}
}

test( "four people and every rule" , async ( { owner , browser , host } ) => {
	test.setTimeout( 900_000 );
	const contexts = [];
	try {
		const pages = [ owner ];
		for ( const name of [ "Alex" , "Kim" , "Robin" ] ) {
			const link = await invite( owner , host );
			const context = await browser.newContext();
			contexts.push( context );
			const page = await context.newPage();
			await join( page , link , name );
			await isOpen( page );
			pages.push( page );
		}
		await owner.evaluate( () => Letting.vouch() );
		const frames = await Promise.all( pages.map( ( page ) => openApp( page , host ) ) );
		const accounts = await Promise.all( pages.map( ( page ) => page.evaluate( () => {
			// Each question has a test of its own.
			Ask.show = async () => true;
			return Page.current.me.id;
		} ) ) );
		const [ rules , below ] = [ new Rules() , randomly( 20_261_226 ) ];
		const ids = [];
		const call = ( who , work , ...values ) => run( frames[ who ] , work , ...values );
		const memberOf = ( who , right ) => ( { ...typeof who === "number" ? { account: accounts[ who ] } : { group: ids[ Number( who.slice( 6 ) ) ] } , can: right && RIGHTS[ right.can ] , ...right?.manages && { manages: true } } );
		const anyRight = () => below( 5 ) === 0 ? { can: 2 , manages: true } : { can: below( 3 ) , manages: false };

		for ( let maker = 0; maker < 3; maker++ ) {
			ids.push( ( await call( maker , ( name ) => host.groups.create( name ) , `Group ${maker}` ) ).id );
			rules.groups.push( { maker , members: new Map( [ [ maker , { can: 2 , manages: true } ] ] ) } );
		}

		const steps = {
			async make( who , step ) {
				if ( rules.docs.length >= 12 ) return null;
				const group = below( 2 ) === 0 ? below( 3 ) : null;
				const doc = { id: `doc-${step}` , owner: who , title: `${step}` , group , members: null };
				const own = group === null ? { can: 2 } : rules.groups[ group ].members.get( who );
				const got = await call( who , ( id , title , group ) => host.docs.create( "cards" , { title , lines: [] } , { id , ...group && { group } } ).then( () => "" ) , doc.id , doc.title , group === null ? null : ids[ group ] );
				expect( got , `step ${step}` ).toBe( own ? own.can === 0 ? "read_only" : "" : "needs_group" );
				if ( got === "" ) rules.docs.push( doc );
				return doc;
			},
			async share( who , step , doc ) {
				const to = below( 3 ) === 0 ? `group ${below( 3 )}` : below( 4 );
				if ( to === who || to === doc.owner ) return;
				const right = below( 4 ) === 0 ? null : typeof to === "number" ? anyRight() : { can: below( 3 ) , manages: false };
				const isMember = typeof to === "number" || right === null || rules.groups[ Number( to.slice( 6 ) ) ].members.has( who );
				const want = !rules.of( who , doc ) ? "not_found" : !rules.mayShare( who , doc ) ? "not_allowed" : isMember ? "" : "bad_list";
				const got = await call( who , ( id , members ) => host.docs.share( "cards" , id , members ).then( () => "" ) , doc.id , [ memberOf( to , right ) ] );
				expect( got , `step ${step}: ${who} shares with ${to}` ).toBe( want );
				if ( got !== "" ) return;
				const before = doc.group === null ? doc.members ?? new Map( [ [ doc.owner , { can: 2 , manages: true } ] ] ) : new Map( [ [ `group ${doc.group}` , { can: 2 , manages: false } ] ] );
				const members = new Map( before );
				// Whoever does not manage the list that the doc is under makes another one.
				if ( !members.get( who )?.manages ) members.set( who , { can: 2 , manages: true } );
				if ( right ) members.set( to , right ); else members.delete( to );
				Object.assign( doc , { group: null , members } );
			},
			async leave( who , step , doc ) {
				const got = await call( who , ( id ) => host.docs.leave( "cards" , id ).then( () => "" ) , doc.id );
				const isOnIt = doc.group === null && Boolean( doc.members?.has( who ) );
				const isLast = isOnIt && [ ...doc.members ].every( ( [ one , { manages } ] ) => one === who || !manages );
				expect( got , `step ${step}: ${who} leaves` ).toBe( !rules.of( who , doc ) ? "not_found" : doc.owner === who || !isOnIt || isLast ? "bad_list" : "" );
				if ( got === "" ) doc.members.delete( who );
			},
			async group( who , step ) {
				const at = below( 3 );
				const [ { maker , members } , to ] = [ rules.groups[ at ] , below( 4 ) ];
				if ( to === who || to === maker ) return;
				const right = below( 3 ) === 0 ? null : anyRight();
				const got = await call( who , ( id , member ) => host.groups.change( id , member ).then( () => "" ) , ids[ at ] , memberOf( to , right ) );
				const own = members.get( who );
				// A group is also known to whoever has a doc that is shared with it.
				expect( own?.manages ? [ "" ] : own ? [ "not_allowed" ] : [ "not_found" , "not_allowed" ] , `step ${step}: ${who} changes group ${at}` ).toContain( got );
				if ( got !== "" ) return;
				if ( right ) members.set( to , right ); else members.delete( to );
			},
			async quit( who , step ) {
				const at = below( 3 );
				const { maker , members } = rules.groups[ at ];
				if ( who === maker ) return;
				const got = await call( who , ( id ) => host.groups.leave( id ).then( () => "" ) , ids[ at ] );
				if ( members.has( who ) ) expect( got , `step ${step}: ${who} leaves group ${at}` ).toBe( "" );
				else expect( [ "not_found" , "bad_list" , "not_allowed" ] , `step ${step}: ${who} leaves group ${at}` ).toContain( got );
				members.delete( who );
			},
			async save( who , step , doc ) {
				const own = rules.of( who , doc );
				const isAdded = below( 2 ) === 0;
				const work = isAdded ? ( id , text ) => host.docs.addToList( "cards" , id , "lines" , [ text ] ).then( () => "" ) : ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" );
				const want = !own ? "not_found" : own.can === 0 ? "read_only" : own.can === 1 && !isAdded ? "add_only" : "";
				expect( await call( who , work , doc.id , `${step}` ) , `step ${step}: ${who} saves` ).toBe( want );
				if ( want === "" && !isAdded ) doc.title = `${step}`;
			},
		};
		const kinds = [ "make" , "share" , "share" , "share" , "leave" , "group" , "group" , "quit" , "save" , "save" , "save" ];
		for ( let step = 0; step < STEPS; step++ ) {
			const kind = kinds[ below( kinds.length ) ];
			const doc = rules.docs[ below( Math.max( rules.docs.length , 1 ) ) ];
			if ( !doc && kind !== "make" ) continue;
			await steps[ kind ]( below( 4 ) , step , doc );
			const seen = doc ?? rules.docs[ 0 ];
			if ( !seen ) continue;
			const got = await Promise.all( frames.map( ( frame ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data , can } ) => `${data.title} ${can ?? "change"}` ) , seen.id ) ) );
			const want = frames.map( ( _ , who ) => {
				const own = rules.of( who , seen );
				return own ? `${seen.title} ${RIGHTS[ own.can ]}` : "not_found";
			} );
			expect( got , `step ${step}: after ${kind}` ).toEqual( want );
			if ( step % 50 !== 49 ) continue;
			const lists = await Promise.all( frames.map( ( frame ) => run( frame , () => host.docs.list( "cards" ).then( ( all ) => all.map( ( { id } ) => id ).sort() ) ) ) );
			expect( lists , `step ${step}` ).toEqual( frames.map( ( _ , who ) => rules.docs.filter( ( doc ) => rules.of( who , doc ) ).map( ( { id } ) => id ).sort() ) );
		}
	} finally {
		await Promise.all( contexts.map( ( context ) => context.close() ) );
	}
} );

test( "a group with many docs takes a new member at once" , async ( { owner , browser , host } ) => {
	test.setTimeout( 180_000 );
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Noor" );
		await isOpen( page );
		await owner.evaluate( () => Letting.vouch() );
		const [ mine , theirs ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		const account = await page.evaluate( () => Page.current.me.id );
		await owner.evaluate( () => { Ask.show = async () => true; } );
		const id = await run( mine , async () => {
			const { id } = await host.groups.create( "Large" );
			for ( let at = 0; at < 500; at += 50 ) await host.docs.batch( Array.from( { length: 50 } , ( _ , more ) => ( { verb: "docs.create" , input: { collection: "cards" , id: `large-${at + more}` , data: { title: "Text" } , group: id } } ) ) );
			return id;
		} );
		const start = Date.now();
		await run( mine , ( id , account ) => host.groups.change( id , { account , can: "read" } ).then( () => "" ) , id , account );
		const count = await run( theirs , async () => {
			let [ count , cursor ] = [ 0 , "" ];
			do {
				const items = await host.docs.list( "cards" , { limit: 1000 , ...cursor && { cursor } } );
				count += items.filter( ( { id } ) => id.startsWith( "large-" ) ).length;
				cursor = items.next;
			} while ( cursor );
			return count;
		} );
		const took = Date.now() - start;
		console.log( `500 docs for a new member: ${took} ms` );
		expect( count ).toBe( 500 );
		expect( took ).toBeLessThan( 2000 );
	} );
} );
