import { matchSorter } from 'match-sorter'
import type { Contact } from './types'

export const contactsAPI = {
  getContacts: async (query?: string) => {
    await fakeNetwork()
    let contacts = get()
    if (query) {
      contacts = matchSorter(contacts, query, { keys: ['first', 'last'] })
    }
    return contacts.sort((a, b) =>
      a.last < b.last ? -1 : a.last > b.last ? 1 : a.createdAt - b.createdAt,
    )
  },
  getContact: async (id: string) => {
    await fakeNetwork()
    const contacts = get()
    const contact = contacts.find((item) => item.id === id)
    return contact ?? null
  },
}

function get(): Array<Contact> {
  return JSON.parse(localStorage.getItem('contacts') ?? '[]')
}

function set(contacts: Array<Contact>) {
  localStorage.setItem('contacts', JSON.stringify(contacts))
}

async function fakeNetwork() {
  return new Promise((res) => {
    setTimeout(res, Math.random() * 800)
  })
}
