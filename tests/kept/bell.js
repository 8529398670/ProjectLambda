// What somebody was told and what they chose about it. No device is in it, because every host that
// opens this would send to it.
export async function tell( client , page ) {
	await client.send( "notices.choose" , { quiet: { from: "21:30" , to: "06:45" , zone: "Europe/Berlin" } , tells_names: true , was_asked: true } );
	const say = ( input ) => client.doc( page , "notices.send" , input );
	await say( { title: "First" , text: "Ä text" , link: "/card/one" , doc: { collection: "cards" , id: "readable-one" } , tag: "one" } );
	await say( { text: "Urgent" , urgency: "high" } );
	await say( { title: "Later" , until: "2090-01-31T09:00:00Z" } );
	const { items } = await client.send( "notices.list" );
	await client.send( "notices.read" , { ids: [ items.at( -1 ).id ] } );
	return lookAtBell( client );
}

// lookAtBell gives what is there of apps. The host itself can say more at any time.
export async function lookAtBell( client ) {
	const { items } = await client.send( "notices.list" );
	const { quiet , tells_names , also_looking } = await client.send( "notices.choices" );
	return { items: items.filter( ( { title } ) => title.startsWith( "Test" ) ) , quiet , tells_names , also_looking };
}
