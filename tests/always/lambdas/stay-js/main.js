// The same as the lambda stay, for the runner of WebAssembly, with fewer orders.
export default async ( note , { request_id } ) => {
	const now = note ?? { count: 0 };
	let isOver = false;

	const live = async () => {
		while ( !isOver ) {
			if ( ( await host.call( "always.alive" ) ).stop ) return;
			await new Promise( ( then ) => setTimeout( then , 300 ) );
		}
	};
	const work = async () => {
		for await ( const event of host.stream( "docs.watch" , { after: now.at } ) ) {
			if ( event.kind === "stop" ) return;
			if ( event.kind === "open" ) {
				now.at = event.at;
				await host.call( "docs.create" , { collection: "a" , id: `start-${request_id}` , data: {} } );
			}
			if ( event.kind !== "changed" ) continue;
			now.at = { [ event.collection ]: event.next };
			for ( const { id } of event.docs.filter( ( doc ) => doc.id.startsWith( "do-" ) ) ) {
				const { order } = ( await host.call( "docs.get" , { collection: "a" , id } ) ).data;
				now.count++;
				await host.call( "run.save" , { note: now } );
				await host.call( "docs.create" , { collection: "a" , id: id.replace( "do-" , "did-" ) , data: { count: now.count } } );
				if ( order === "end" ) throw new Error( "I was told to end" );
			}
		}
	};
	await Promise.race( [ live() , work() ] );
	isOver = true;
	await host.call( "run.save" , { note: now } );
};
