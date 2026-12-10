<script lang="ts">
  import {
    Accordion,
    AccordionHeader,
    AccordionItem,
    AccordionPanel,
    AccordionTrigger,
  } from '@ui-sdk/svelte/accordion';
  import { FAQ_ITEMS } from '../data/landing';
  import styles from './FaqAccordion.module.css';
</script>

<Accordion
  class={styles.accordion}
  aria-label="Frequently asked questions"
  defaultValue={['why-another']}
>
  {#each FAQ_ITEMS as item (item.value)}
    <AccordionItem class={styles.item} value={item.value}>
      <AccordionHeader class={styles.header}>
        <AccordionTrigger class={styles.trigger}>
          <span>{item.question}</span>
          <span class={styles.plus} aria-hidden="true"></span>
        </AccordionTrigger>
      </AccordionHeader>
      <AccordionPanel class={styles.panel}>
        <div class={styles.answer}>
          {#each item.answer as paragraph (paragraph)}
            <p>{paragraph}</p>
          {/each}
        </div>
      </AccordionPanel>
    </AccordionItem>
  {/each}
</Accordion>
