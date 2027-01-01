// Everything that a page of a kept data folder shows of it, in a form that two programs can be
// compared by.

// How many of the newest steps are undone and done again.
export const newestSteps = 4;

const byName = ( one , other ) => one < other ? -1 : Number( one > other );

// all gives every item of a verb that gives them in parts.
async function all( ask , input , mark = "cursor" ) {
	const items = [];
	for ( let cursor; ; ) {
		const part = await ask( { ...input , ...cursor && { [ mark ]: cursor } } );
		items.push( ...part.items );
		if ( !part.next ) return items;
		cursor = part.next;
	}
}

// stateOf gives the data of each doc by its ID.
export async function stateOf( client , page ) {
	const items = await all( ( input ) => client.doc( page , "docs.list" , input ) , { collection: "cards" } );
	return Object.fromEntries( items.map( ( { id , data } ) => [ id , data ] ).sort( ( [ one ] , [ other ] ) => byName( one , other ) ) );
}

// lookAt gives the docs of another account, with their files.
async function lookAt( client , account ) {
	const page = await client.page( "/test" , account );
	const doc = ( verb , input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	const files = {};
	for ( const id of Object.keys( await stateOf( client , page ) ) ) {
		files[ id ] = await Promise.all( ( await doc( "files.list" , { doc: id } ) ).items.map( async ( { id } ) => ( await doc( "files.get" , { file: id } ) ).blob.text() ) );
	}
	const { me , instance } = page;
	return { me , instance , docs: await stateOf( client , page ) , trash: ( await doc( "docs.trash" , {} ) ).items.map( ( { id } ) => id ) , files };
}

// lookAsOther opens docs as somebody who is not the owner, with their recovery key.
export async function lookAsOther( client , { recovery , account } ) {
	await client.recover( new Uint8Array( Buffer.from( recovery , "base64" ) ) );
	client.Connection.end( client.Connection.current );
	client.Transport.csrf = ( await client.send( "session.me" ) ).csrf;
	const { name , role } = await client.send( "session.me" );
	return JSON.parse( JSON.stringify( { name , role , ...await lookAt( client , account ) } ) );
}

// lookAtPeople gives what an admin sees of an instance, without when somebody was there last.
export async function lookAtPeople( client , instance ) {
	const ask = ( verb ) => client.send( verb , { instance } );
	const members = ( await ask( "members.list" ) ).items.map( ( { id , name , role , ends , is_over } ) => ( { id , name , role , ends , is_over } ) );
	const limits = {};
	for ( const { id } of members ) limits[ id ] = ( await client.send( "everyone.look" , { account: id } ) ).use.limits;
	const invites = ( await ask( "invites.list" ) ).items.map( ( { id , state , role , places , count , joined } ) => ( { id , state , role , places , count , joined } ) );
	// Up to version 109 an app could not be for groups.
	const apps = ( await ask( "app_rights.list" ) ).items.map( ( { groups = [] , ...app } ) => ( { ...app , ...groups.length > 0 && { groups } } ) );
	return JSON.parse( JSON.stringify( { members , limits , invites , left: ( await ask( "members.left" ) ).items , apps , all: ( await ask( "instances.limits" ) ).limits } ) );
}

// look gives all of it. The program of a version that had one account only has no others.
export async function look( client , page , accounts = [] ) {
	const doc = ( verb ) => ( input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	const docs = ( await all( doc( "docs.list" ) , {} ) ).sort( ( one , other ) => byName( one.id , other.id ) );
	const trash = ( await all( doc( "docs.trash" ) , {} ) ).sort( ( one , other ) => byName( one.id , other.id ) );
	const [ copies , files ] = [ {} , {} ];
	for ( const { id } of docs ) {
		copies[ id ] = await all( doc( "docs.copies" ) , { id } );
		files[ id ] = await Promise.all( ( await all( doc( "files.list" ) , { doc: id } ) ).map( async ( file ) => {
			const read = async ( size ) => ( await client.doc( page , "files.get" , { file: file.id , ...size && { size } } ) ).blob.text();
			const text = await read();
			return { ...file , length: text.length , start: text.slice( 0 , 40 ) , small: file.copies.length > 0 ? await read( "small" ) : null };
		}));
	}
	// Up to version 133 nothing was marked that was signed with a key that counts no more.
	for ( const one of [ ...trash , ...Object.values( copies ).flat() ] ) delete one.is_doubtful;
	const steps = ( await all( ( input ) => client.raw( page , "actions.list" , input ) , {} , "before" ) ).map( ( { action , at , docs } ) => ( { action , at , docs: docs?.length } ) );
	const jobs = ( await client.send( "jobs.list" , {} ) ).items.map( ( { id , lambda , state } ) => ( { id , lambda , state } ) );
	const results = {};
	for ( const { id } of jobs ) results[ id ] = await client.answer( page , { verb: "lambdas.result" , input: { id } } ).then( ( { result , error } ) => result ?? error?.code );
	// Up to version 109 nobody could share anything.
	const members = {};
	for ( const { id } of client.Sharing ? docs.filter( ( { id } ) => id.endsWith( "-shared" ) || id.endsWith( "-lent" ) ) : [] ) {
		const { members: found } = await client.Sharing.access( page , client.Docs.collection( page , { collection: "cards" } ) , id );
		members[ id ] = found.map( ( { account , group , can } ) => ( { account , group , can } ) );
	}
	// Up to version 111 nobody could make links or drop boxes.
	const boxes = {};
	const links = client.Links ? ( await client.Links.list( page , {} ) ).items.map( ( { id , kind , works } ) => ( { id , kind , works } ) ).sort( ( one , other ) => byName( one.id , other.id ) ) : [];
	for ( const { id } of client.Links ? docs.filter( ( { id } ) => id.endsWith( "-lent" ) ) : [] ) {
		const on = { collection: "cards" , doc: id };
		for ( const { id: box , is_open , count } of ( await client.Links.boxes( page , on ) ).items ) {
			boxes[ box ] = { is_open , count , entries: ( await client.Links.entries( page , { ...on , box } ) ).items.map( ( { data } ) => data ) };
		}
	}
	// Up to version 115 the owner could pick nothing.
	const picked = client.Picks && ( await client.send( "security.read" ) ).pick?.versions.map( ( { text } ) => text );
	const devices = ( await client.send( "devices.list" , {} ) ).devices.map( ( { id , name , opens_docs } ) => ( { id , name , opens_docs } ) ).sort( ( one , other ) => byName( one.id , other.id ) );
	const { look: own , name , role } = await client.send( "session.me" );
	// Programs up to version 103 do not give the ID of the app.
	// The programs before 126 do not tell the color.
	const { me , instance , app: { id: _ , color: _color , ...app } } = page;
	const others = [];
	for ( const account of accounts ) others.push( await lookAt( client , account ) );
	return JSON.parse( JSON.stringify( { person: { own , name , role } , page: { me , instance , app } , docs , trash , copies , files , steps , jobs , results , devices , others , ...Object.keys( members ).length > 0 && { members } , ...links.length > 0 && { links , boxes } , ...picked && { picked } } ) );
}
