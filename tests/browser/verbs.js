import { expect } from "./fixtures.js";

// useAllVerbs uses the doc verbs as a page does. The results are the same in both modes.
export async function useAllVerbs( frame , mode ) {
	const docs = await frame.evaluate( async () => {
		const id = "k" + Date.now();
		const made = await host.docs.create( "cards" , { title: "Milk" } , { id } );
		await host.docs.set( "cards" , id , { done: true } , { base_revision: made.revision } );
		const conflict = await host.docs.set( "cards" , id , {} , { base_revision: 1 } ).catch( ( error ) => error );
		const read = await host.docs.get( "cards" , id );
		const again = await host.docs.create( "cards" , {} , { id } ).catch( ( error ) => error );
		const many = await host.docs.get( "cards" , [ id , "not-there" ] );
		const [ added ] = await host.docs.batch( [ { verb: "docs.create" , input: { collection: "cards" , data: {} } } ] );
		const listed = await host.docs.list( "cards" );
		const sum = await host.docs.addToNumber( "cards" , id , "/size/grams" , 2.5 );
		await host.docs.addToList( "cards" , id , "tags" , [ "a" , "b" ] );
		await host.docs.addToList( "cards" , id , "tags" , [ "b" , "c" ] , { skip_present: true } );
		const { removed } = await host.docs.removeFromList( "cards" , id , "tags" , [ "a" ] );
		const some = await host.docs.get( "cards" , id , { fields: [ "/size/grams" , "tags" ] } );
		const listedSome = ( await host.docs.list( "cards" , { fields: [ "tags" ] } ) ).find( ( doc ) => doc.id === id );
		await host.docs.remove( "cards" , id , [ "done" ] );
		const wrongType = await host.docs.addToNumber( "cards" , id , "title" , 1 ).catch( ( error ) => error );
		const none = await host.docs.set( "cards" , id + "-none" , { a: 1 } ).catch( ( error ) => error );
		const made2 = await host.docs.set( "cards" , id + "-made" , { a: 1 } , { create: true } );
		const wrongBatch = await host.docs.batch( [
			{ verb: "docs.set" , input: { collection: "cards" , id , fields: { title: "Lost" } } },
			{ verb: "docs.set" , input: { collection: "cards" , id: id + "-none" , fields: {} } },
		] ).catch( ( error ) => error );
		const twice = await host.docs.batch( [
			{ verb: "docs.add_to_number" , input: { collection: "cards" , id , field: "n" , by: 2 } },
			{ verb: "docs.add_to_number" , input: { collection: "cards" , id , field: "n" , by: 3 } },
		] );
		const found = await host.docs.query( "cards" , { where: { field: "n" , op: "is" , value: 5 } , sort: [ { field: "n" } ] , totals: { values: [ { field: "n" , give: [ "sum" ] } ] } } );
		const paged = await host.send( "docs.list" , { collection: "cards" , limit: 1 } );
		const next = await host.send( "docs.list" , { collection: "cards" , limit: 1 , cursor: paged.next } );
		const kept = await host.docs.get( "cards" , id );
		await host.docs.replace( "cards" , id , { title: "Bread" } );
		await host.docs.delete( "cards" , id );
		const gone = await host.docs.get( "cards" , id ).catch( ( error ) => error );
		const notListed = await host.docs.list( "boards" ).catch( ( error ) => error );
		const readOnly = await host.docs.create( "reports" , {} ).catch( ( error ) => error );
		const notJson = await host.docs.create( "cards" , { size: 1n } ).catch( ( error ) => error );
		const notSent = await host.docs.create( "cards" , { run() {} } ).catch( ( error ) => error );
		const described = await host.send( "host.describe" );
		return {
			mode: read.mode,
			data: read.data,
			createdBySet: [ made2.created , made2.revision ],
			index: wrongBatch.details.index,
			twice: twice.map( ( { value } ) => value ),
			found: found.items.some( ( doc ) => doc.id === id ) && found.totals[ 0 ].values[ 0 ].sum % 5 === 0,
			paged: paged.items.length === 1 && next.items[ 0 ].uuid > paged.items[ 0 ].uuid,
			kept: kept.data.title,
			added: [ sum.value , removed , some.data , listedSome.data ],
			conflict: [ conflict.status , conflict.code , conflict.details.revision , conflict instanceof host.Error ],
			many: [ many.items.length , many.missing ],
			listed: [ id , added.id ].every( ( one ) => listed.some( ( doc ) => doc.id === one ) ),
			codes: [ gone , again , wrongType , none , wrongBatch , notListed , readOnly , notJson , notSent ].map( ( error ) => error.code ),
			describes: described.verbs.includes( "docs.set" ),
		};
	} );
	expect( docs ).toEqual( {
		mode,
		data: { title: "Milk" , done: true },
		createdBySet: [ true , 1 ],
		index: 1,
		twice: [ 2 , 5 ],
		found: true,
		paged: true,
		kept: "Milk",
		added: [ 2.5 , 1 , { size: { grams: 2.5 } , tags: [ "b" , "c" ] } , { tags: [ "b" , "c" ] } ],
		conflict: [ 412 , "changed" , 2 , true ],
		many: [ 1 , [ "not-there" ] ],
		listed: true,
		codes: [ "not_found" , "id_taken" , "bad_input" , "not_found" , "not_found" , "not_listed" , "not_allowed" , "bad_request" , "bad_request" ],
		describes: true,
	} );
}
