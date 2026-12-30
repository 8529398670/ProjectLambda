// Schedules, triggers and a webhook. None is due while this is opened again, however late that is:
// the times are far away, and nothing goes on by itself that would reach another machine.
const FAR = "2090-01-31T09:00:00Z";

export async function plan( client , page , instance ) {
	const save = ( input ) => client.doc( page , "schedules.save" , { lambda: "lambdas/docs" , ...input } );
	await save( { name: "once" , label: "Far away" , at: FAR , input: { requests: [] } , collections: { cards: "read" } } );
	const yearly = await save( { name: "yearly" , cron: "30 7 29 2 *" , zone: "Europe/Berlin" , collections: { cards: "change" } } );
	await client.doc( page , "schedules.pause" , { id: yearly.id } );
	const watch = await save( { name: "watch" , changes: "cards" , collections: { cards: "read" } } );
	await client.doc( page , "schedules.pause" , { id: watch.id } );
	const account = page.me.id;
	const { apps } = await client.send( "my_schedules.choices" , { account } );
	const app = apps.find( ( { lambdas } ) => lambdas.some( ( { name } ) => name === "test/lambdas/docs" ) );
	await client.send( "my_schedules.save" , { account , app: app.id , name: "By hand" , lambda: "test/lambdas/docs" , at: FAR } );
	await client.send( "webhooks.save" , { instance , name: "there" , address: "https://example.com/hook" } );
}

// receive makes webhooks for what comes in: one that changes docs, and one that only adds them.
export async function receive( client , page ) {
	const account = page.me.id;
	const { apps } = await client.send( "my_schedules.choices" , { account } );
	const app = apps.find( ( { lambdas } ) => lambdas.some( ( { name } ) => name === "test/lambdas/hook" ) );
	const made = [];
	for ( const [ name , does ] of [ [ "changes" , "change" ] , [ "adds" , "add" ] ] ) {
		const { right } = await client.send( "hooks.save" , { account , app: app.id , name , is_new: true , lambda: "test/lambdas/hook" , collections: { cards: does } , per_minute: 7 } );
		if ( right ) await client.Granting.allowOn( page , right , [ "cards" ] );
		const { address } = await client.send( "hooks.address" , { instance: page.instance.id , name } );
		made.push( { name , way: new URL( address ).pathname } );
	}
	return { made , seen: await lookAtIncoming( client ) };
}

// lookAtIncoming gives all but the start of the addresses, because each run has a port of its own.
export async function lookAtIncoming( client ) {
	const { items } = await client.send( "hooks.list" );
	const ways = [];
	for ( const { name , instance } of items ) ways.push( new URL( ( await client.send( "hooks.address" , { name , instance: instance.id } ) ).address ).pathname );
	return { items , ways };
}

export async function lookAtSchedules( client , instance ) {
	const { items } = await client.send( "my_schedules.list" );
	const { items: hooks } = await client.send( "webhooks.list" , { instance } );
	// Programs up to version 133 do not give the ID of the app.
	return { items: items.map( ( { next_at , app_id: _ , ...one } ) => ( { ...one , has_next: Boolean( next_at ) } ) ).sort( ( a , b ) => a.name < b.name ? -1 : 1 ) , hooks , instance };
}
