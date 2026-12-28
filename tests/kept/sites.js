// An app with a public site that has two versions, and an update that waits for its time.
import { readFile , writeFile } from "node:fs/promises";
import path from "node:path";

const APP = `name: Blog
slug: blog
icon: globe2
instances: [home]
pages: {/: test/pages/start}
sites:
  main: {address: "http://localhost:7999", published_by: [test/lambdas/docs]}
`;

export async function publish( host , client ) {
	const file = path.join( host.folder , "blog.yaml" );
	await writeFile( file , APP );
	await host.command( "add-app" , file );
	const { items: [ { app , name , sum } ] } = await client.send( "sites.settings" );
	await client.send( "sites.allow" , { app , name , sum } );
	const page = await client.page( "/blog" );
	const ask = async ( verb , input ) => {
		const { answers: [ { result , error } ] } = await client.raw( page , "lambdas.call" , { lambda: "lambdas/docs" , input: { requests: [ { verb: `sites.${verb}` , input } ] } } );
		if ( error ) throw new Error( `sites.${verb}: ${error.message}` );
		return result;
	};
	const later = new Date( Date.now() + 360 * 24 * 60 * 60 * 1000 ).toISOString();
	for ( const [ text , at ] of [ [ "one" ] , [ "two" ] , [ "three" , later ] ] ) {
		const { update } = await ask( "begin" , { site: "main" } );
		await ask( "put" , { update , items: [ { path: "index.html" , text: `<!--part:menu-->${text}` } , { path: `${text}.txt` , text: text.repeat( 1000 ) } , ...( text === "one" ? [ { part: "menu" , text: "<nav></nav>" } ] : [] ) ] } );
		await ask( "finish" , { update , ...at && { at } } );
	}
	return { app , name , seen: await lookAtSite( host , client , { app , name } ) };
}

// lookAtSite gives what the site server would see, and what the owner does.
export async function lookAtSite( host , client , { app , name } ) {
	const live = path.join( host.folder , "data/sites/live" );
	const { files , parts } = JSON.parse( await readFile( path.join( live , "localhost.json" ) , "utf8" ) );
	const texts = {};
	for ( const [ place , { file } ] of Object.entries( { ...files , ...parts } ) ) texts[ place ] = await readFile( path.join( live , "files" , file ) , "utf8" );
	const { items: versions } = await client.send( "sites.versions" , { app , name } );
	const { items } = await client.send( "sites.settings" );
	return { texts , versions , times: items.find( ( one ) => one.app === app ).times };
}
