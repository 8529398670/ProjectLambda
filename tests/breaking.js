// Ends the host at any moment of what an owner does: changes, deletes, undos and files. After
// each of these all of it is there or nothing, and in the end everything goes back to the
// start and forth again. Half of the hosts cannot read the docs. There only a browser can undo, so
// that part is left out.
import { randomly } from "./browser/random.js";
import { TestHost } from "./browser/host.js";

const HOSTS = Number( process.env.BREAKING_HOSTS ?? 4 );
const ROUNDS = Number( process.env.BREAKING_ROUNDS ?? 15 );
// The longest time from a request to the end of the host, in milliseconds.
const LONGEST = 25;
const SIZE = 9_000_000;

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
const same = ( one , other ) => JSON.stringify( one ) === JSON.stringify( other );

class Owner {
	constructor( host , seed ) {
		Object.assign( this , { host , random: randomly( seed ) , made: 0 , texts: new Map() } );
	}

	async open() {
		this.page = await this.host.client.page( "/test" );
		this.host.client.Files.TRY_FOR = 1;
	}

	async ask( verb , input ) {
		const { result , error } = await this.host.client.answer( this.page , { verb , input } );
		if ( error ) throw Object.assign( new Error( `${verb}: ${error.code}: ${error.message}` ) , { code: error.code } );
		return result;
	}

	// state gives all docs with their files. Each file has to open and be what was sent.
	async state() {
		const { items } = await this.ask( "docs.list" , { collection: "cards" , limit: 500 } );
		const all = {};
		for ( const { id , data } of items.sort( ( a , b ) => a.id < b.id ? -1 : 1 ) ) {
			const files = ( await this.ask( "files.list" , { collection: "cards" , doc: id } ) ).items;
			all[ id ] = { data , files: files.map( ( { id , name } ) => `${id} ${name}` ).sort() };
			for ( const { id: file , name } of files ) {
				const text = await ( await this.ask( "files.get" , { file } ) ).blob.text();
				if ( text !== this.texts.get( name ) ) throw new Error( `the file ${name} is not what was sent` );
			}
		}
		return all;
	}

	// pick makes up what comes next.
	pick( state ) {
		const { random } = this;
		const ids = Object.keys( state );
		const id = ids[ random( ids.length || 1 ) ];
		const card = { collection: "cards" , id };
		const file = state[ id ]?.files[ 0 ]?.split( " " )[ 0 ];
		const make = () => [ "docs.create" , { collection: "cards" , id: `d${++this.made}` , data: { n: 0 , l: [ random( 9 ) ] } } ];
		if ( ids.length < 2 ) return make();
		const put = () => {
			const name = `f${++this.made}`;
			const text = name.repeat( random( 3 ) ? 20 : Math.ceil( SIZE / name.length ) );
			this.texts.set( name , text );
			return [ "files.put" , { collection: "cards" , doc: id , file: new File( [ text ] , name ) , name } ];
		};
		const kinds = [ make , put , put,
			() => [ "docs.set" , { ...card , fields: { n: ++this.made } } ],
			() => [ "docs.batch" , { changes: ids.map( ( id ) => ( { verb: "docs.add_to_number" , input: { collection: "cards" , id , field: "n" , by: 1 } } ) ) } ],
			() => [ "docs.delete" , card ],
			...( file ? [ () => [ "files.delete" , { file } ] ] : [] ),
		];
		return kinds[ random( kinds.length ) ]();
	}

	// press takes the last thing back or does it again.
	async press( direction ) {
		const { error } = await this.host.client.ask( { verb: `actions.${direction}` , input: {} , key: this.page.key } );
		if ( error ) throw new Error( `actions.${direction}: ${error.code}: ${error.message}` );
	}
}

async function work( own ) {
	const isReadable = own % 2 === 0;
	const host = await TestHost.start( { isReadable } );
	const owner = new Owner( host , own * 1000 + 7 );
	const counts = { early: 0 , late: 0 };
	try {
		await owner.open();
		const states = [ await owner.state() ];
		let at = 0;
		for ( let round = 0; round < ROUNDS; round++ ) {
			const isBack = isReadable && at > 2 && owner.random( 4 ) === 0;
			const [ verb , input ] = isBack ? [ "undo" ] : owner.pick( states[ at ] );
			const go = () => isBack ? owner.press( "undo" ) : owner.ask( verb , input );
			const first = go().catch( ( error ) => error );
			await pause( owner.random( verb === "files.put" ? LONGEST * 8 : LONGEST ) );
			await host.kill();
			await first;
			await host.relaunch();
			await owner.open();
			let now = await owner.state();
			if ( same( now , states[ at ] ) ) {
				counts.late++;
				await go();
				now = await owner.state();
			} else counts.early++;
			if ( same( now , states[ at ] ) ) throw new Error( `${verb} did nothing` );
			if ( isBack ) {
				at--;
				if ( !same( now , states[ at ] ) ) throw new Error( `an undo gave ${JSON.stringify( now )} instead of ${JSON.stringify( states[ at ] )}` );
			} else {
				states.splice( ++at , Infinity , now );
			}
		}
		if ( !isReadable ) return counts;
		for ( ; at > 0; ) {
			await owner.press( "undo" );
			if ( !same( await owner.state() , states[ --at ] ) ) throw new Error( `the undo to ${at} gave something else` );
		}
		for ( ; at < states.length - 1; ) {
			await owner.press( "redo" );
			if ( !same( await owner.state() , states[ ++at ] ) ) throw new Error( `the redo to ${at} gave something else` );
		}
		return counts;
	} catch ( error ) {
		error.message += `\nthe log ends with:\n${host.log.split( "\n" ).slice( -8 ).join( "\n" )}`;
		throw error;
	} finally {
		await host.stop();
	}
}

const all = await Promise.all( Array.from( { length: HOSTS } , ( _ , own ) => work( own ) ) );
const [ early , late ] = [ "early" , "late" ].map( ( name ) => all.reduce( ( sum , one ) => sum + one[ name ] , 0 ) );
console.log( `ok     ${early + late} ends, ${early} of them after it was saved and ${late} before` );
// Without both kinds, this shows nothing.
process.exit( early > 0 && late > 0 ? 0 : 1 );
