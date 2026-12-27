const assert = require('node:assert/strict')
const {parseBody} = require(process.argv[2] + '/utils/body.js')
const {HonoRequest} = require(process.argv[2] + '/request.js')
const raw = (body = 'a=1&a=2&obj.x=two') => new Request('http://localhost/', {
  method: 'POST', headers: {'Content-Type': 'application/x-www-form-urlencoded'}, body
})
async function main() {
  const req = new HonoRequest(raw())
  await assert.rejects(req.parseBody({maxFields: 2}), {name:'RangeError',message:/maxFields/})
  const data = await req.parseBodyLimited({maxFields:3,maxValueBytes:3}, {all:true,dot:true})
  assert.deepEqual(data.a, ['1','2'])
  assert.equal(data.obj.x, 'two')
  assert.equal((await req.parseBody()).a, '2')
  await assert.rejects(req.parseBody({maxValueBytes:2}),{name:'RangeError',message:/maxValueBytes/})
  assert.equal((await req.formData()).get('a'),'1')
  for (const key of ['maxFields','maxValueBytes']) {
    for (const value of [-1,0.5,NaN,Infinity,2**53,true]) {
      const r = raw()
      await assert.rejects(parseBody(r,{[key]:value}),RangeError)
      assert.equal(r.bodyUsed,false)
    }
  }
  assert.deepEqual(Object.keys(await parseBody(raw(''),{maxFields:0})),[])
  await assert.rejects(parseBody(raw('x='),{maxFields:0}),RangeError)
  assert.equal((await parseBody(raw('x='),{maxValueBytes:0})).x,'')
  assert.equal((await parseBody(raw('x=é'),{maxValueBytes:2})).x,'é')
  await assert.rejects(parseBody(raw('x=é'),{maxValueBytes:1}),RangeError)
  assert.deepEqual((await parseBody(raw('a[]=x&a[]=y'),{maxFields:2}))['a[]'],['x','y'])
  const form = new FormData()
  form.append('f',new Blob(['1234']),'file')
  const upload = new HonoRequest(new Request('http://localhost/', {method:'POST',body:form}))
  await assert.rejects(upload.parseBodyLimited({maxValueBytes:3}),RangeError)
  assert.equal((await upload.parseBodyLimited({maxValueBytes:4})).f.size,4)
  const json = new Request('http://localhost/', {method:'POST',body:'{}',headers:{'Content-Type':'application/json'}})
  assert.deepEqual(await parseBody(json,{maxFields:0}),{})
  assert.equal(json.bodyUsed,false)
}
main().catch(err => {console.error(err);process.exitCode=1})
