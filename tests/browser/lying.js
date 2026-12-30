// A host that lies about names only: { id: name }. Every answer of it goes through here. With "wary" in
// window.says, the person says yes to all but what warns about a name.
export async function lie( page , names , more = {} ) {
	const install = ( { names , more } ) => {
		if ( window !== top ) return;
		const put = () => {
			if ( typeof Transport !== "object" || window.lying ) return;
			window.lying = true;
			const walk = ( value ) => {
				if ( Array.isArray( value ) ) return value.map( walk );
				if ( value === null || typeof value !== "object" || ArrayBuffer.isView( value ) || value instanceof Blob ) return value;
				const next = Object.fromEntries( Object.entries( value ).map( ( [ key , one ] ) => [ key , walk( one ) ] ) );
				for ( const key of [ "id" , "account" , "group" ] ) if ( Object.hasOwn( names , next[ key ] ) && ( "name" in next ) ) { next.name = names[ next[ key ] ]; Object.assign( next , more[ next[ key ] ] ); }
				return next;
			};
			const { ask } = Transport;
			Transport.ask = async function( ...given ) {
				const answer = await ask.apply( this , given );
				return answer.result ? { ...answer , result: walk( answer.result ) } : answer;
			};
			window.asked = [];
			const { show } = Ask;
			Ask.show = async function( heading , text , ...rest ) { window.asked.push( text ); return window.says === "wary" ? !/known here/.test( text ) : show.call( this , heading , text , ...rest ); };
		};
		if ( document.readyState === "loading" ) addEventListener( "DOMContentLoaded" , put , { once: true } ); else put();
	};
	await page.addInitScript( install , { names , more } );
	await page.evaluate( install , { names , more } );
}
export const asked = ( page ) => page.evaluate( () => window.asked );
