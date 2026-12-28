// What a script does with the library, the same in Node and in a page.
export async function useAll( connect , options , marker ) {
	const seen = {};
	const host = await connect( options );
	const id = `made-${Math.random().toString( 36 ).slice( 2 )}`;
	seen.me = typeof ( await host.me() ).id;
	await host.docs.create( "cards" , { title: marker , n: 1 , list: [] } , { id } );
	await host.docs.set( "cards" , id , { more: "ä 🔑" } );
	await host.docs.addToNumber( "cards" , id , "n" , 41 );
	const { data , revision } = await host.docs.get( "cards" , id );
	seen.doc = { data , revision };
	seen.found = ( await host.docs.query( "cards" , { where: { field: "title" , op: "is" , value: marker } } ) ).items.length;
	seen.listed = ( await host.docs.list( "cards" , { limit: 1 } ) ).some( ( one ) => one.id === id );
	seen.missing = await host.docs.get( "cards" , "not-there" ).then( () => "" , ( error ) => error.code );

	// More than two pieces, and one with nothing in it.
	const bytes = new Uint8Array( 4_500_000 ).map( ( _ , at ) => at * 31 % 251 );
	const file = await host.files.put( "cards" , id , new Blob( [ bytes ] , { type: "video/mp4" } ) , { name: `${marker} ü.mp4` } );
	const { blob , ...about } = await host.files.get( file.id );
	const back = new Uint8Array( await blob.arrayBuffer() );
	seen.file = { name: about.name , type: blob.type , size: about.size , isSame: back.length === bytes.length && back.every( ( one , at ) => one === bytes[ at ] ) };
	const empty = await host.files.put( "cards" , id , new Blob( [] ) , { name: "empty" } );
	seen.empty = ( await host.files.get( empty.id ) ).blob.size;
	seen.files = ( await host.files.list( "cards" , id ) ).map( ( { name } ) => name ).sort();
	await host.files.delete( empty.id );

	seen.called = ( await host.call( "test/lambdas/echo" , { a: 1 } ) ).input;
	const job = await host.start( "test/lambdas/worker" , { steps: [ { say: "said" } , { verb: "run.save" , input: { note: "saved" } } ] } );
	const kinds = new Set();
	for await ( const event of host.follow( job ) ) kinds.add( event.kind );
	seen.job = { isFollowed: kinds.has( "state" ) , state: ( await host.job( job ) ).state , log: ( await host.jobLog( job ) ).length > 0 };
	await host.docs.delete( "cards" , id );
	seen.trash = ( await host.docs.trash( "cards" ) ).some( ( one ) => one.id === id );
	return seen;
}

export const wanted = ( marker ) => ( {
	me: "string",
	doc: { data: { title: marker , n: 42 , list: [] , more: "ä 🔑" } , revision: 3 },
	found: 1,
	listed: true,
	missing: "not_found",
	file: { name: `${marker} ü.mp4` , type: "video/mp4" , size: 4_500_000 , isSame: true },
	empty: 0,
	files: [ `${marker} ü.mp4` , "empty" ].sort(),
	called: { a: 1 },
	job: { isFollowed: true , state: "finished" , log: true },
	trash: true,
});
